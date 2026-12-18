//! One user session of a connection: a server session with its own Session
//! actor (link, transaction, epoch, tokens, upkeep), backend and run lock.
//! Everything that depends on one server session lives here; the
//! connection (`crate::Connection`) holds 1..=limit of them.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;

use crate::control::{self, CancelError, CancelPath, CancelUnavailable, Canceller, Target};
use crate::run::{RUN, RunDone, RunHandle, RunShared};
use crate::session::{self, Epoch, Link, RollbackCause, SessionEvents, SessionSnapshot, TxnError, TxnId};
use crate::stream::{self, StreamEvent, StreamOutcome, StreamSummary};
use crate::{
    APPROVED, AppliedEdits, COMMIT_UNKNOWN, ConnectError, Engine, ErrorKind, Exec, Executed, GateStop, Origin, Outcome,
    ReconnectMode, SESSION_LOST, ServerInfo, SessionBackend, SessionId, SessionSchema, Shared, Stage, StageState,
    RUN_NAMES, RUN_SOURCE, RUN_STATEMENT, StatementClass, StatementResult, Tracer, UNRECORDED, gate, in_flight_of, safety, sql,
};
use crate::gate::{Confirmation, Gated, Reason, RefuseReason, Refusal, RunRequest};
use crate::plan::Plan;

/// One server session of a connection, with its own Session actor.
/// A statement as `exec` sends it: its text, and for a generated edit its
/// bound values (the only statements that carry binds).
#[derive(Clone, Copy)]
pub(crate) struct Stmt<'a> {
    pub text: &'a str,
    pub bound: Option<&'a crate::bind::BoundStatement>,
    /// What the user typed, when `text` is a rewrite of it (the terminal's
    /// Oracle LIMIT): History records this; Activity shows `text`.
    pub typed: Option<&'a str>,
}

impl<'a> From<&'a str> for Stmt<'a> {
    fn from(text: &'a str) -> Self {
        Self { text, bound: None, typed: None }
    }
}

impl<'a> From<&'a String> for Stmt<'a> {
    fn from(text: &'a String) -> Self {
        Self { text, bound: None, typed: None }
    }
}

impl<'a> From<&'a crate::bind::BoundStatement> for Stmt<'a> {
    fn from(b: &'a crate::bind::BoundStatement) -> Self {
        Self { text: &b.sql, bound: Some(b), typed: None }
    }
}

pub struct UserSession {
    pub id: SessionId,
    pub(crate) shared: Arc<Shared>,
    pub(crate) actor: Arc<session::Session>,
    backend: parking_lot::RwLock<Arc<SessionBackend>>,
    /// Held for a whole run, and by commit, rollback, grid edits, schema
    /// switches, replays and the automatic ROLLBACK: nothing slips between a
    /// run's statements.
    pub(crate) run_lock: tokio::sync::Mutex<()>,
    info: parking_lot::RwLock<ServerInfo>,
    session_schema: parking_lot::RwLock<SessionSchema>,
    /// What the control lane cancels for this session.
    address: parking_lot::RwLock<Target>,
    tracer: Tracer,
    /// Its server id for its Activity lines (changes on reconnect).
    pid: crate::PidCell,
    /// Runs started on the session (for close).
    runs: Mutex<Vec<Weak<RunShared>>>,
    /// Closing: queued runs never start.
    closing: AtomicBool,
    /// The statement-timeout watchdog said once that it cannot cancel.
    timeout_warned: AtomicBool,
    /// The server transaction check (phase 14n) failed on MySQL/MariaDB:
    /// not asked again on this session.
    txn_check_off: AtomicBool,
    /// A terminal's Oracle NLS formats (parameter, value): set when it
    /// opens, followed by a typed ALTER SESSION, sent again on reconnect.
    terminal_nls: parking_lot::Mutex<Vec<(&'static str, String)>>,
    /// MySQL: the warnings the last user statement raised (its packets'
    /// count; the console's `warnings` reads them only when there are some).
    last_warnings: std::sync::atomic::AtomicU32,
    /// MySQL: the SHOW WARNINGS rows (level, code, message) of the last
    /// statement that counted warnings, read right after it, before any of
    /// Jnana's follow-up queries could replace the server's list.
    warning_rows: parking_lot::Mutex<Vec<(String, String, String)>>,
    /// MySQL: what the last terminal step returned after its result (a
    /// CALL's further result sets and closing OK, the rest of a delimited
    /// group up to its first error), in order. Replaced by every step.
    more_results: parking_lot::Mutex<Vec<StatementResult>>,
    /// PostgreSQL: the notices the last user statement raised, in order
    /// (also when it failed). Replaced by every user statement.
    last_notices: parking_lot::Mutex<Vec<crate::Notice>>,
    /// MySQL: the session's autocommit as read from the server after a
    /// statement that set it (`SET autocommit = 0`); `None`: as the profile
    /// set it up (off on a confirm-commits connection). Cleared when the
    /// session is replaced.
    autocommit_on: parking_lot::Mutex<Option<bool>>,
    /// MySQL: autocommit is off on the session as Jnana set it up for
    /// Confirm commits (at connect, or since [`Self::follow_confirm_commits`]).
    confirm_applied: AtomicBool,
    /// The statements sent next are an agent's with its Autocommit off
    /// (phase 19): they follow Confirm commits whatever the connection's
    /// setting, so a write leaves the agent's transaction open. Set before
    /// each run by the terminal ([`Self::set_manual_commit`]).
    manual_commit: AtomicBool,
    /// Oracle: DBMS_OUTPUT is on (a query tab's session turns it on when it
    /// opens and after a reconnect; a user statement's
    /// `DBMS_OUTPUT.ENABLE` too) and no user statement turned it off since,
    /// so a query tab's statements drain it into their notices.
    output_enabled: AtomicBool,
    /// Oracle: the user turned DBMS_OUTPUT off (`DBMS_OUTPUT.DISABLE`, and
    /// no ENABLE since): Jnana does not turn it back on, a reconnect
    /// included.
    output_off_by_user: AtomicBool,
    /// An AI agent's terminal (docs/AGENTS.md): its name tags the session's
    /// Activity lines, and its access can make the session read-only.
    agent: Option<crate::AgentSession>,
    /// Its tag on Activity lines: the agent's name and current reason.
    agent_tag: Option<Arc<crate::AgentTag>>,
    /// Who runs now (phase 9): the agent's access applies only to its runs.
    runner: parking_lot::Mutex<crate::Runner>,
    /// The server session was set read-only for the agent (Postgres, MySQL);
    /// false again on a new session.
    server_read_only: AtomicBool,
}

/// The note on a `SET autocommit = 1` that committed the open transaction.
pub const AUTOCOMMIT_COMMITTED: &str = "Turning autocommit on committed the open transaction.";

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<UserSession>();
};

impl UserSession {
    /// Builds session `id` around an opened backend; its events go to the
    /// connection's merged stream. The upkeep starts with
    /// [`session::start_upkeep`].
    pub(crate) fn new(id: SessionId, shared: Arc<Shared>, backend: SessionBackend, info: ServerInfo, latency: Option<Duration>) -> Arc<Self> {
        Self::new_for(id, shared, backend, info, latency, None, None)
    }

    /// [`UserSession::new`] for an agent's terminal (`agent`), or the user's
    /// (`None`). `display`: the name the agent registered ("Qa31Bot"), on
    /// its rows from the first one.
    pub(crate) fn new_for(
        id: SessionId,
        shared: Arc<Shared>,
        backend: SessionBackend,
        info: ServerInfo,
        latency: Option<Duration>,
        agent: Option<crate::AgentSession>,
        display: Option<&str>,
    ) -> Arc<Self> {
        let fanout = shared.clone();
        // MySQL: what connecting set up (the profile's safety statements).
        let shared_confirm_off = shared.profile.engine == Engine::MySql
            && shared.profile.engine.capabilities().confirm_commits_turns_autocommit_off
            && shared.profile.confirms_commits();
        // The pool settles the connection again when what pins it may have
        // changed (a transaction ended, the session was lost or replaced);
        // from a task, never under the session's lock.
        let me: Arc<std::sync::OnceLock<Weak<UserSession>>> = Arc::default();
        let settle = me.clone();
        let publish: session::Publish = Arc::new(move |e| {
            fanout.fanout.session(id, e);
            if matches!(
                e,
                session::SessionEvent::TxnCommitted(_)
                    | session::SessionEvent::TxnRolledBack { .. }
                    | session::SessionEvent::TxnOutcomeUnknown { .. }
                    | session::SessionEvent::SessionLost { .. }
                    | session::SessionEvent::Reconnected { .. }
                    | session::SessionEvent::ReconnectFailed { .. }
            ) && let Some(user) = settle.get().cloned()
            {
                crate::runtime().spawn(async move {
                    if let Some(user) = user.upgrade() {
                        user.shared.pool_settle(&user);
                    }
                });
            }
        });
        let actor = Arc::new(session::Session::with(
            session::TxnPolicy::of(&shared.profile),
            shared.clock.clone(),
            latency,
            shared.ids.clone(),
            Some(publish),
        ));
        actor.apply(session::Input::Ping { alive: true, rtt: latency, epoch: Epoch::FIRST });
        let weak = Arc::downgrade(&actor);
        let on_append: Arc<dyn Fn(u64) + Send + Sync> = Arc::new(move |seq| {
            if let Some(s) = weak.upgrade() {
                s.apply(session::Input::LogAppended { seq });
            }
        });
        let pid: crate::PidCell = Arc::new(parking_lot::RwLock::new(Some(info.session_id.clone()).filter(|s| !s.is_empty())));
        let mut tracer = shared.tracer.for_session(id, on_append).on_lane(crate::Lane::Query, pid.clone());
        let agent_tag = agent.as_ref().map(|a| Arc::new(crate::AgentTag::named(a.name.clone(), display)));
        tracer.agent = agent_tag.clone();
        let address = backend.target();
        let user = Arc::new(Self {
            id,
            shared,
            actor,
            backend: parking_lot::RwLock::new(Arc::new(backend)),
            run_lock: tokio::sync::Mutex::new(()),
            info: parking_lot::RwLock::new(info),
            session_schema: Default::default(),
            address: parking_lot::RwLock::new(address),
            tracer,
            pid,
            runs: Mutex::new(Vec::new()),
            closing: AtomicBool::new(false),
            timeout_warned: AtomicBool::new(false),
            txn_check_off: AtomicBool::new(false),
            terminal_nls: parking_lot::Mutex::new(Vec::new()),
            last_warnings: std::sync::atomic::AtomicU32::new(0),
            warning_rows: parking_lot::Mutex::new(Vec::new()),
            more_results: parking_lot::Mutex::new(Vec::new()),
            last_notices: parking_lot::Mutex::new(Vec::new()),
            autocommit_on: parking_lot::Mutex::new(None),
            confirm_applied: AtomicBool::new(shared_confirm_off),
            manual_commit: AtomicBool::new(false),
            output_enabled: AtomicBool::new(false),
            output_off_by_user: AtomicBool::new(false),
            runner: parking_lot::Mutex::new(if agent.is_some() { crate::Runner::Agent } else { crate::Runner::User }),
            server_read_only: AtomicBool::new(false),
            agent,
            agent_tag,
        });
        let _ = me.set(Arc::downgrade(&user));
        user
    }

    /// What pins this connection to its tab now (read outside the pool's lock).
    pub(crate) fn pool_facts(&self) -> crate::pool::Facts {
        let snap = self.snapshot();
        crate::pool::Facts { txn: snap.txn.is_some(), state: self.actor.state_pin(), lost: snap.link == Link::Lost }
    }

    /// A lease or run on this connection ended: the pool settles it.
    pub(crate) fn pool_use_ended(&self) {
        let facts = self.pool_facts();
        let now = self.shared.clock.now();
        self.shared.pool_step(|c| c.use_ended(self.id, &facts, now));
    }

    /// Why this connection holds state of the user's that exists only here
    /// (`SET search_path`, a temporary table…), pinning it to its tab.
    pub fn state_pin(&self) -> Option<String> {
        self.actor.state_pin()
    }

    pub(crate) fn backend(&self) -> Arc<SessionBackend> {
        self.backend.read().clone()
    }

    pub fn engine(&self) -> Engine {
        self.shared.profile.engine
    }

    fn profile(&self) -> &crate::ConnectionProfile {
        &self.shared.profile
    }

    /// The session's complete state now (link, transaction, running
    /// statement, latency, epoch).
    pub fn snapshot(&self) -> SessionSnapshot {
        self.actor.snapshot()
    }

    /// This session's events alone (the connection's merged stream is
    /// [`crate::Connection::events`]).
    pub fn events(&self) -> SessionEvents {
        self.actor.subscribe()
    }

    /// Server details of this session (its pid / thread / SID,serial).
    pub fn server_info(&self) -> ServerInfo {
        self.info.read().clone()
    }

    /// The server's id for this session, as lock waits name it
    /// ([`crate::Connection::blockers`]): PostgreSQL's backend pid, MySQL's /
    /// MariaDB's connection id, Oracle's SID. Follows a reconnect; `None`
    /// when the server didn't say.
    pub fn server_session_id(&self) -> Option<i64> {
        server_session_id_of(self.pid.read().as_deref()?)
    }

    /// The session's current schema as last read (see
    /// [`UserSession::refresh_current_schema`]).
    pub fn current_schema(&self) -> Option<String> {
        self.session_schema.read().current.clone()
    }

    /// PostgreSQL: the session's `search_path` as last read.
    pub fn search_path(&self) -> Option<String> {
        self.session_schema.read().search_path.clone()
    }

    /// The exact statement [`UserSession::set_current_schema`] runs.
    pub fn schema_switch_sql(&self, schema: &str) -> String {
        sql::schema_switch_sql(self.engine(), schema, self.search_path().as_deref())
    }

    fn in_transaction(&self) -> bool {
        self.snapshot().txn.is_some()
    }

    /// Time left before the open transaction rolls back by itself.
    pub fn auto_rollback_in(&self) -> Option<Duration> {
        self.snapshot().txn?.remaining(self.actor.now())
    }

    // -----------------------------------------------------------------------
    // Cancel
    // -----------------------------------------------------------------------

    /// Whether a dropped run sends a cancel (a failed lane is retried).
    pub(crate) fn cancel_available(&self) -> bool {
        self.cancel_unavailable().is_none()
    }

    /// Why this session cannot cancel, unless a retry might (a failed lane).
    pub(crate) fn cancel_unavailable(&self) -> Option<CancelUnavailable> {
        match self.shared.control.path() {
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { .. }) => None,
            CancelPath::Unavailable(u) => Some(u),
            _ => {
                if let Target::OracleSidSerial(s) = &*self.address.read()
                    && s.is_empty()
                    && self.shared.control.path() == CancelPath::ControlSession
                {
                    return Some(CancelUnavailable::SessionIdUnknown { user: self.server_info().current_user });
                }
                None
            }
        }
    }

    /// Cancels `run` when it is the statement running on this session now
    /// (checked under the session's lock, so a cancel never reaches another
    /// run). Through the control lane, or Oracle's break.
    pub(crate) async fn cancel_running(&self, run: session::RunId) -> Result<(), CancelError> {
        if let Some(u) = self.cancel_unavailable() {
            return Err(CancelError::Unavailable(u));
        }
        if !self.actor.is_running(run) {
            return Err(CancelError::NotRunning);
        }
        if self.shared.control.path() == CancelPath::Break {
            let started = Instant::now();
            let r = control::interrupt(&self.backend()).map_err(|e| e.to_string());
            self.tracer.record(Origin::Internal, "-- cancel (break)", started, r.clone().map(|_| "cancel requested".into()));
            return r.map_err(CancelError::Failed);
        }
        let target = self.address.read().clone();
        self.shared.cancel_with(&target, &self.tracer).await
    }

    fn canceller(&self) -> Canceller {
        // The cancel runs on the control lane, its own server session: it is
        // logged as the lane's (`session: None`), like every lane statement.
        Canceller { lane: self.shared.clone(), target: self.address.read().clone(), tracer: self.shared.tracer.clone() }
    }

    // -----------------------------------------------------------------------
    // Owned runs
    // -----------------------------------------------------------------------

    /// Runs `work` as an owned run: waits for the run lock (a dropped
    /// handle while waiting never starts it), then runs it to its end. The
    /// task is never aborted.
    pub(crate) fn start_owned<T, F>(self: &Arc<Self>, work: impl FnOnce(Arc<Self>) -> F + Send + 'static) -> (RunHandle, RunDone<T>)
    where
        T: Send + 'static,
        F: std::future::Future<Output = T> + Send + 'static,
    {
        let shared = RunShared::new(Arc::downgrade(self));
        {
            let mut runs = self.runs.lock();
            runs.retain(|r| r.strong_count() > 0);
            runs.push(Arc::downgrade(&shared));
        }
        let handle = RunHandle::new(shared.clone(), self.id);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let me = self.clone();
        // The run keeps the connection busy (out of the pool) until it ends.
        self.shared.pool_step(|c| {
            c.use_started(self.id);
            Vec::new()
        });
        let in_use = InUse(self.clone());
        crate::runtime().spawn(async move {
            let in_use = in_use;
            let guard = tokio::select! {
                g = me.run_lock.lock() => Some(g),
                _ = shared.wait_dropped() => None,
            };
            let Some(guard) = guard else {
                shared.finish();
                return;
            };
            if me.closing.load(Ordering::SeqCst) || !shared.start() {
                shared.finish();
                return;
            }
            let out = RUN.scope(shared.clone(), work(me.clone())).await;
            shared.finish();
            // The pool settles the run (not busy; pinned when it left state
            // on the connection) before the caller hears it ended, so what
            // the caller does next sees the connection as the run left it.
            drop(guard);
            drop(in_use);
            let _ = tx.send(out);
        });
        (handle, RunDone::new(rx))
    }

    /// Streams a script typed by the user (see [`UserSession::stream_as`]).
    pub fn start_streaming(
        self: &Arc<Self>,
        script: &str,
        row_limit: usize,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> (RunHandle, RunDone<Gated<()>>) {
        let script = script.to_string();
        let file = req.run_source();
        let names = Arc::new(req.names.clone());
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            let run = RUN_SOURCE.scope(file, RUN_NAMES.scope(names, s.stream_as(gate::Source::Typed, &script, row_limit, req, tx)));
            crate::as_run_of(agent, tab, run).await
        })
    }

    /// [`UserSession::start_streaming`] for statements Jnana wrote for the
    /// user (a table query): in Activity, not in History.
    pub fn start_streaming_unrecorded(
        self: &Arc<Self>,
        script: &str,
        row_limit: usize,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> (RunHandle, RunDone<Gated<()>>) {
        let script = script.to_string();
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            crate::as_run_of(agent, tab, UNRECORDED.scope((), s.stream_as(gate::Source::Generated, &script, row_limit, req, tx))).await
        })
    }

    /// Runs a script statement by statement, collecting results.
    pub fn start_script(self: &Arc<Self>, script: &str, row_limit: usize, req: RunRequest) -> (RunHandle, RunDone<Gated<Vec<StatementResult>>>) {
        let script = script.to_string();
        let file = req.run_source();
        let names = Arc::new(req.names.clone());
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            let run = RUN_SOURCE.scope(file, RUN_NAMES.scope(names, s.script_as(gate::Source::Typed, &script, row_limit, req)));
            crate::as_run_of(agent, tab, run).await
        })
    }

    /// Runs one statement exactly as given, through the gate: a terminal's
    /// step (its text is not split again, so a MySQL body written with
    /// another `delimiter` or a PL/SQL block stays whole). In History.
    pub fn start_console(self: &Arc<Self>, stmt: &str, row_limit: usize, req: RunRequest) -> (RunHandle, RunDone<Gated<StatementResult>>) {
        self.start_console_typed(stmt, None, row_limit, req)
    }

    /// [`UserSession::start_console`] for a statement the console wrote for
    /// what the user typed (`typed`: [`crate::console::Console::typed_for`],
    /// e.g. `exec :n := 41 + 1` for its bind-variable block): the
    /// transaction's writes and History list `typed`; Activity shows `stmt`.
    pub fn start_console_typed(
        self: &Arc<Self>,
        stmt: &str,
        typed: Option<&str>,
        row_limit: usize,
        req: RunRequest,
    ) -> (RunHandle, RunDone<Gated<StatementResult>>) {
        let stmt = stmt.to_string();
        let typed = typed.map(str::to_string);
        let file = req.run_source();
        let names = Arc::new(req.names.clone());
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            let run = RUN_SOURCE.scope(file, RUN_NAMES.scope(names, s.console_as(&stmt, typed.as_deref(), row_limit, req)));
            crate::as_run_of(agent, tab, run).await
        })
    }

    async fn console_as(&self, stmt: &str, typed: Option<&str>, row_limit: usize, req: RunRequest) -> Gated<StatementResult> {
        // MySQL: a group of statements sent with one delimiter (`a; b //`)
        // runs one by one and stops at its first error, as the server does
        // with the client's multi-statement text. The gate checks each.
        let group = match self.engine() {
            Engine::MySql => crate::console::mysql_statements(stmt),
            _ => Vec::new(),
        };
        let statements = if group.len() > 1 { group } else { vec![stmt.to_string()] };
        self.more_results.lock().clear();
        let approved = match self.gated_run(gate::Source::Typed, &statements, req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        let run = async {
            if let [_] = statements.as_slice() {
                // Oracle's LIMIT rewrite happens in `exec`, as for a query tab.
                let input = Stmt { text: stmt, bound: None, typed: typed.filter(|t| *t != stmt) };
                return self.run_stmt_all(input, row_limit, Origin::User, gate::Source::Typed).await;
            }
            let mut first: Option<StatementResult> = None;
            let mut more = Vec::new();
            for (i, s) in statements.iter().enumerate() {
                // A dropped run: `exec` sends nothing and says so (an error).
                let (r, extra) =
                    RUN_STATEMENT.scope(i, self.run_stmt_all(Stmt::from(s.as_str()), row_limit, Origin::User, gate::Source::Typed)).await;
                let failed = |r: &StatementResult| matches!(r.outcome, crate::Outcome::Error(_) | crate::Outcome::Unknown(_));
                let stop = failed(&r) || extra.iter().any(failed);
                match first {
                    None => first = Some(r),
                    Some(_) => more.push(r),
                }
                more.extend(extra);
                if stop {
                    break;
                }
            }
            // The step's result stands for the group typed (its follow-up
            // reads the rest); History and Activity list each statement.
            let mut first = first.expect("a group has statements");
            first.sql = stmt.to_string();
            (first, more)
        };
        let (r, more) = APPROVED.scope(approved, run).await;
        *self.more_results.lock() = more;
        // A terminal's NLS format, as typed, is kept for its reconnects.
        if self.id.is_terminal()
            && self.engine() == Engine::Oracle
            && !matches!(r.outcome, crate::Outcome::Error(_) | crate::Outcome::Unknown(_))
            && let Some((param, value)) = crate::console::nls_setting(stmt)
        {
            self.set_terminal_nls(param, value);
        }
        Gated::Ran(r)
    }

    /// MySQL: whether autocommit is off on the session, so the next write
    /// opens a transaction: as the user last set it (`SET autocommit = 0`),
    /// else as the profile set it up (a confirm-commits connection).
    pub fn autocommit_off(&self) -> bool {
        if self.engine() != Engine::MySql {
            return false;
        }
        match *self.autocommit_on.lock() {
            Some(on) => !on,
            None => self.confirm_applied.load(Ordering::Relaxed),
        }
    }

    /// MySQL: Confirm commits changed since this session set autocommit up
    /// (the terminal's Autocommit checkbox): before the user's next
    /// statement, outside a transaction, the session follows it. Not after
    /// the user typed their own `SET autocommit` (theirs stands).
    async fn follow_confirm_commits(&self) {
        if self.engine() != Engine::MySql || !self.engine().capabilities().confirm_commits_turns_autocommit_off || self.autocommit_on.lock().is_some() {
            return;
        }
        let want_off = self.confirms_now();
        if self.confirm_applied.load(Ordering::Relaxed) == want_off || self.snapshot().txn.is_some() || !self.actor.usable() {
            return;
        }
        let sql = if want_off { "SET SESSION autocommit = 0" } else { "SET SESSION autocommit = 1" };
        let started = Instant::now();
        let mut sink = stream::Sink::collect(1);
        let status = match self.backend().execute(sql, &[], &mut sink, None).await {
            Ok(Exec::Affected(_) | Exec::Rows) => {
                self.confirm_applied.store(want_off, Ordering::Relaxed);
                Ok("done".to_string())
            }
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        self.tracer.record(Origin::Internal, sql, started, status);
    }

    /// MySQL: the warnings the last user statement on this session raised.
    pub(crate) fn last_warnings(&self) -> u32 {
        self.last_warnings.load(Ordering::Relaxed)
    }

    /// MySQL: the SHOW WARNINGS rows (level, code, message) read right
    /// after the last statement that counted warnings.
    pub(crate) fn warning_rows(&self) -> Vec<(String, String, String)> {
        self.warning_rows.lock().clone()
    }

    /// MySQL: what the last terminal step ([`UserSession::start_console`])
    /// returned after its result, in order: a CALL's further result sets
    /// and its closing OK (`Affected`), the rest of a delimited group up to
    /// and including its first error. Each shows like a result of its own
    /// (an error one stops the source as any failed step does). Taken once.
    pub fn take_more_results(&self) -> Vec<StatementResult> {
        std::mem::take(&mut *self.more_results.lock())
    }

    /// PostgreSQL: the notices (`RAISE NOTICE`, warnings) the last user
    /// statement raised, in order, also when it failed. Taken once. The
    /// terminal gets them as text through [`crate::console::server_output`].
    pub fn take_notices(&self) -> Vec<crate::Notice> {
        std::mem::take(&mut *self.last_notices.lock())
    }

    /// Sets one of a terminal's NLS formats (sent again on reconnect).
    pub(crate) fn set_terminal_nls(&self, param: &'static str, value: String) {
        let mut nls = self.terminal_nls.lock();
        match nls.iter_mut().find(|(p, _)| *p == param) {
            Some(e) => e.1 = value,
            None => nls.push((param, value)),
        }
    }

    /// A terminal's NLS formats as ALTER SESSION statements.
    pub(crate) fn terminal_nls_sql(&self) -> Vec<String> {
        self.terminal_nls.lock().iter().map(|(p, v)| format!("ALTER SESSION SET {p} = '{}'", v.replace('\'', "''"))).collect()
    }

    /// Logs a statement Jnana ran on this session outside a run's path.
    pub(crate) fn trace(&self, origin: Origin, sql: &str, started: Instant, status: Result<String, String>) {
        self.tracer.record(origin, sql, started, status);
    }

    /// Oracle query tab: turns DBMS_OUTPUT on for its session (when it
    /// opens), so PUT_LINE from a block shows in its Messages. See
    /// [`UserSession::enable_tab_output_on`].
    pub(crate) async fn enable_tab_output(&self) {
        let backend = self.backend();
        let on = self.enable_tab_output_on(&backend).await;
        self.output_enabled.store(on, Ordering::Relaxed);
    }

    /// `DBMS_OUTPUT.ENABLE(NULL)` on `backend` (logged as Internal; best
    /// effort) for an Oracle query tab's session, unless the user turned
    /// DBMS_OUTPUT off. Terminals have their own setup (and their own read).
    /// True when output is on.
    async fn enable_tab_output_on(&self, backend: &crate::SessionBackend) -> bool {
        if self.id.is_terminal() || self.engine() != Engine::Oracle || self.output_off_by_user.load(Ordering::Relaxed) {
            return false;
        }
        const SQL: &str = "BEGIN DBMS_OUTPUT.ENABLE(NULL); END;";
        let started = Instant::now();
        let mut sink = stream::Sink::collect(0);
        let status = match backend.execute(SQL, &[], &mut sink, None).await {
            Ok(crate::Exec::Error(e)) => Err(e),
            Ok(_) => Ok("enabled".to_string()),
            Err(e) => Err(format!("{e:#}")),
        };
        let on = status.is_ok();
        self.trace(Origin::Internal, SQL, started, status);
        on
    }

    /// [`UserSession::start_script`] kept out of History (paging a table query).
    pub fn start_script_unrecorded(
        self: &Arc<Self>,
        script: &str,
        row_limit: usize,
        req: RunRequest,
    ) -> (RunHandle, RunDone<Gated<Vec<StatementResult>>>) {
        let script = script.to_string();
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            crate::as_run_of(agent, tab, UNRECORDED.scope((), s.script_as(gate::Source::Generated, &script, row_limit, req))).await
        })
    }

    /// Runs the statement of `src` under byte offset `cursor`.
    #[allow(clippy::type_complexity)]
    pub fn start_statement_at(
        self: &Arc<Self>,
        src: &str,
        cursor: usize,
        row_limit: usize,
        req: RunRequest,
    ) -> (RunHandle, RunDone<Gated<Option<(Range<usize>, StatementResult)>>>) {
        let src = src.to_string();
        let file = req.run_source();
        let names = Arc::new(req.names.clone());
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            let run = RUN_SOURCE.scope(file, RUN_NAMES.scope(names, s.statement_at(&src, cursor, row_limit, req)));
            crate::as_run_of(agent, tab, run).await
        })
    }

    /// The server's plan for one statement (see [`UserSession::explain`]).
    pub fn start_explain(self: &Arc<Self>, sql_text: &str, analyze: bool, req: RunRequest) -> (RunHandle, RunDone<Result<Gated<Plan>>>) {
        let sql_text = sql_text.to_string();
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move { crate::as_run_of(agent, tab, s.explain(&sql_text, analyze, req)).await })
    }

    /// Whether the current owned run (if any) may send its next statement.
    fn run_may_send() -> bool {
        RUN.try_with(|r| r.may_send()).unwrap_or(true)
    }

    // -----------------------------------------------------------------------
    // Schema and liveness
    // -----------------------------------------------------------------------

    /// Makes `schema` the session's current schema with
    /// [`UserSession::schema_switch_sql`], logged as Internal activity, then
    /// reads the current schema back. Waits for a running statement first.
    /// The connection then stays pinned to the tab holding it (its schema
    /// is no longer the others').
    pub async fn set_current_schema(&self, schema: &str) -> Result<()> {
        self.switch_schema(schema, true).await
    }

    /// [`UserSession::set_current_schema`] for the connection's own choice
    /// (the database picked when connecting): it pins nothing.
    pub async fn set_default_schema(&self, schema: &str) -> Result<()> {
        self.switch_schema(schema, false).await
    }

    async fn switch_schema(&self, schema: &str, pin: bool) -> Result<()> {
        let _lock = self.run_lock.lock().await;
        let stmt = self.schema_switch_sql(schema);
        // Built from the user's pick: generated SQL, through the gate (a
        // refusal is the error).
        if let Err(stop) = self.gated_run(gate::Source::Generated, std::slice::from_ref(&stmt), RunRequest::default()).await {
            return match stop {
                GateStop::Refused(r) => Err(r.into()),
                GateStop::Confirm(_) => Err(anyhow::anyhow!("Switching the schema needs a confirmation, so it was not run.")),
            };
        }
        let result = self.run_one(&stmt, 0, Origin::Internal, gate::Source::Generated).await;
        let _ = self.refresh_current_schema().await;
        match result.outcome {
            Outcome::Error(e) | Outcome::Unknown(e) => Err(anyhow::anyhow!(e)),
            _ => {
                // The connection now differs from the others in the pool:
                // it stays with the tab that switched it.
                if pin && let Some(reason) = safety::session_pin(&stmt) {
                    self.actor.pin_state(reason);
                }
                Ok(())
            }
        }
    }

    /// Reads the session's current schema from the server (logged as
    /// Internal activity) and stores it; returns it. Callers hold the run
    /// lock (or run inside a run).
    pub(crate) async fn refresh_current_schema(&self) -> Result<Option<String>> {
        let sql = sql::current_schema_sql(self.engine());
        let row = self.session_row(sql).await?;
        let get = |i: usize| row.get(i).cloned().flatten().filter(|s| !s.is_empty());
        let read = SessionSchema {
            current: get(0),
            search_path: if self.engine().dialect().current_schema_reads_path() { get(1) } else { None },
        };
        let current = read.current.clone();
        *self.session_schema.write() = read;
        // The server details follow: MySQL's database is its schema (`USE`);
        // elsewhere the current schema.
        {
            let mut info = self.info.write();
            match self.engine() {
                Engine::MySql => info.current_database = current.clone().unwrap_or_default(),
                _ => info.current_schema = current.clone().unwrap_or_default(),
            }
        }
        Ok(current)
    }

    /// Runs a one-row query on the session (whose state it reads) directly
    /// on the backend, logging it as Internal activity.
    pub(crate) async fn session_row(&self, sql: &str) -> Result<Vec<Option<String>>> {
        if !self.actor.usable() {
            anyhow::bail!(SESSION_LOST);
        }
        let started = Instant::now();
        let mut sink = stream::Sink::collect(1);
        let exec = self.backend().execute(sql, &[], &mut sink, None).await;
        let result = match exec {
            Ok(Exec::Rows) => {
                let rs = sink.into_result_set();
                Ok((0..rs.columns.len()).map(|i| rs.cell(0, i).map(str::to_string)).collect::<Vec<_>>())
            }
            Ok(Exec::Affected(_)) => Err("no rows".to_string()),
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        let status = result.as_ref().map(|_| "1 row".to_string()).map_err(Clone::clone);
        self.tracer.record(Origin::Internal, sql, started, status);
        result.map_err(|e| anyhow::anyhow!(e))
    }

    /// Asks the server whether a transaction is open on this session, and
    /// whether it wrote (phase 14n), with [`session::ServerTxn::query`] on
    /// the same connection. Sent straight to the backend: it is never
    /// logged, so it shows in neither History nor Activity. `None` when it
    /// could not tell, or the engine has no check an ordinary user may run
    /// (MySQL); on MySQL/MariaDB a failure turns the check off for this
    /// session (written to the log, never shown as the statement's output).
    async fn server_txn(&self) -> Option<session::ServerTxn> {
        if self.txn_check_off.load(Ordering::Relaxed) || !self.actor.usable() {
            return None;
        }
        let engine = self.engine();
        let query = session::ServerTxn::query(engine, &self.server_info().version)?;
        let mut sink = stream::Sink::collect(1);
        match self.backend().execute(query, &[], &mut sink, None).await {
            Ok(Exec::Rows) => {
                let rs = sink.into_result_set();
                Some(session::ServerTxn::read(engine, rs.cell(0, 0)))
            }
            // PostgreSQL in an aborted transaction block refuses it with
            // 25P02 ("commands ignored until end of transaction block"):
            // that is the answer (the protocol's status `E`).
            Ok(Exec::Error(e))
                if engine == Engine::Postgres
                    && crate::DbError::parse(engine, &e).sqlstate.as_deref() == Some("25P02") =>
            {
                Some(session::ServerTxn::Aborted)
            }
            other => {
                // Unknown this time. On MySQL/MariaDB it is not asked again.
                if engine == Engine::MySql {
                    let why = match other {
                        Ok(Exec::Error(e)) => e,
                        Err(e) => format!("{e:#}"),
                        Ok(_) => "no rows".into(),
                    };
                    log::info!("transaction check off for this session ({query}): {why}");
                    self.txn_check_off.store(true, Ordering::Relaxed);
                }
                None
            }
        }
    }

    /// What the server said about the user statement that just ran on this
    /// session (`sent`: it reached the server), read in `exec` before the
    /// statement is logged, so its Activity row carries them: PostgreSQL's
    /// notices (already in `sink`); MySQL's SHOW WARNINGS rows when the
    /// statement reported any (read in `send`, right after it); and when
    /// `sink` reads output (a query tab's run) Oracle's DBMS_OUTPUT once
    /// enabled. Each is kept as the server said it. The DBMS_OUTPUT read is
    /// returned as `(elapsed, status)` for the caller to log as Internal
    /// activity right after the statement's own row; a failed read adds no
    /// notices.
    async fn statement_notices(
        &self,
        stmt: &str,
        sink: &stream::Sink<'_>,
        sent: bool,
    ) -> (Vec<crate::Notice>, Option<(Duration, Result<String, String>)>) {
        let mut notices = sink.notices().to_vec();
        if !sent {
            return (notices, None);
        }
        let mut output_read = None;
        match self.engine() {
            // Read right after the statement (see `send`), not now: Jnana's
            // own follow-up queries may have replaced the server's list.
            Engine::MySql if sink.warnings() > 0 => {
                for (level, code, message) in self.warning_rows() {
                    let severity = match level.to_ascii_lowercase().as_str() {
                        "note" => "Note",
                        "error" => "Error",
                        _ => "Warning",
                    };
                    notices.push(crate::Notice { severity, message: format!("{message} (Code {code})"), detail: None, hint: None });
                }
            }
            // A plain query (top-level SELECT / WITH … SELECT) skips the
            // DBMS_OUTPUT read: one round trip less per query. A line a
            // function in it wrote comes with the next statement's output.
            Engine::Oracle
                if sink.reads_output()
                    && self.output_enabled.load(Ordering::Relaxed)
                    && !reads_no_output(stmt)
                    && self.actor.usable() =>
            {
                let backend = self.backend();
                if let crate::SessionBackend::Oracle(o) = &*backend {
                    let started = Instant::now();
                    let r = o.drain_output().await;
                    let status = match &r {
                        Ok(lines) => Ok(format!("{} lines", lines.len())),
                        Err(e) => Err(format!("{e:#}")),
                    };
                    output_read = Some((started.elapsed(), status));
                    if let Ok(lines) = r {
                        notices.extend(lines.into_iter().map(|message| crate::Notice { severity: "OUTPUT", message, detail: None, hint: None }));
                    }
                }
            }
            _ => {}
        }
        (notices, output_read)
    }

    /// Runs a query on the session directly on the backend (all its rows),
    /// logging it as Internal activity.
    async fn session_rows(&self, sql: &str) -> Result<crate::ResultSet> {
        let started = Instant::now();
        let mut sink = stream::Sink::collect(usize::MAX);
        let exec = self.backend().execute(sql, &[], &mut sink, None).await;
        let result = match exec {
            Ok(Exec::Rows) => Ok(sink.into_result_set()),
            Ok(Exec::Affected(_)) => Err("no rows".to_string()),
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        let status = result.as_ref().map(|rs| format!("{} rows", rs.row_count())).map_err(Clone::clone);
        self.tracer.record(Origin::Internal, sql, started, status);
        result.map_err(|e| anyhow::anyhow!(e))
    }

    /// Pings the session and reports the result (a dead one is lost).
    pub async fn check_alive(&self) -> bool {
        let (epoch, backend) = self.actor.current(|| self.backend());
        let alive = backend.ping().await;
        self.actor.apply(session::Input::Ping { alive, rtt: None, epoch });
        alive
    }

    /// Pings the session now, reporting liveness and latency. Never reconnects.
    pub async fn ping(&self) -> Option<Duration> {
        let started = Instant::now();
        let (epoch, backend) = self.actor.current(|| self.backend());
        let alive = tokio::time::timeout(Duration::from_secs(10), backend.ping()).await.unwrap_or(false);
        let rtt = alive.then(|| started.elapsed());
        self.actor.apply(session::Input::Ping { alive, rtt, epoch });
        rtt
    }

    // -----------------------------------------------------------------------
    // Reconnect
    // -----------------------------------------------------------------------

    /// Opens a fresh server session for this one and swaps it in (a new
    /// epoch); its transaction, if any, is gone. Re-establishes the shared
    /// transport first when it is down (a dead tunnel), once.
    pub async fn reconnect_staged(&self, progress: impl Fn(Stage, StageState) + Send + Sync) -> Result<(), ConnectError> {
        self.replace_session(progress, false).await
    }

    /// See [`UserSession::reconnect_staged`]. `announce`: Jnana's own
    /// recovery after a loss, so a failure is published as `ReconnectFailed`.
    pub(crate) async fn replace_session(
        &self,
        progress: impl Fn(Stage, StageState) + Send + Sync,
        announce: bool,
    ) -> Result<(), ConnectError> {
        // Jnana's own rows say what each step was for (reconnect, settings
        // restored, server checked), not "read the catalog".
        crate::opening(crate::Opening::Again, self.replace_session_now(progress, announce)).await
    }

    async fn replace_session_now(
        &self,
        progress: impl Fn(Stage, StageState) + Send + Sync,
        announce: bool,
    ) -> Result<(), ConnectError> {
        use crate::OwnKind;
        let _one_at_a_time = self.shared.reconnecting.lock().await;
        self.actor.apply(session::Input::ReconnectStarted);
        let label = format!("-- reconnect {} {} {}", self.engine().label(), self.profile().target(), self.id);
        let opened = async {
            self.shared.ensure_transport(false, &progress).await?;
            let t = self.shared.transport.read().dial();
            crate::connect::open_session(&t, &self.tracer, &label, &progress).await.map(|r| (r, t.reach))
        }
        .await;
        let ((backend, info), reach) = match opened {
            Ok(v) => v,
            Err(e) => {
                self.actor.apply(session::Input::ReconnectFailed { message: e.to_string(), announce });
                return Err(e);
            }
        };
        if self.closing.load(Ordering::SeqCst) {
            // Closed meanwhile: the new session is not installed or announced.
            let _ = tokio::time::timeout(Duration::from_secs(2), backend.close()).await;
            return Ok(());
        }
        // A terminal's Oracle session gets DBMS_OUTPUT before it is swapped
        // in, as when the terminal opened: no statement runs on it with
        // DBMS_OUTPUT off, so no output is lost after a reconnect.
        if self.id.is_terminal() && self.engine() == Engine::Oracle {
            crate::as_own(OwnKind::RestoreSettings, crate::console::terminal_setup_on(self, &backend)).await;
        }
        // A query tab's Oracle session gets it back too (unless the user
        // turned it off), before any statement runs on it.
        let output_on = crate::as_own(OwnKind::RestoreSettings, self.enable_tab_output_on(&backend)).await;
        let address = backend.target();
        let mut old = None;
        // The swap and the new epoch go together (see `Session::apply_with`).
        self.actor.apply_with(session::Input::Reconnected { latency: Some(reach) }, || {
            old = Some(std::mem::replace(&mut *self.backend.write(), Arc::new(backend)));
        });
        let old = old.expect("swapped");
        *self.info.write() = info.clone();
        *self.pid.write() = Some(info.session_id.clone()).filter(|s| !s.is_empty());
        // The new server details (pid / thread / SID) for the projection.
        self.shared.fanout.publish(crate::ConnectionEvent::SessionOpened { session: self.id, info });
        *self.address.write() = address;
        // A fresh session starts from the server's default schema again,
        // and with the profile's autocommit.
        *self.session_schema.write() = SessionSchema::default();
        *self.autocommit_on.lock() = None;
        // Reconnecting ran the profile's safety statements again.
        let p = &self.shared.profile;
        self.confirm_applied.store(p.engine == Engine::MySql && p.engine.capabilities().confirm_commits_turns_autocommit_off && p.confirms_commits(), Ordering::Relaxed);
        self.output_enabled.store(output_on, Ordering::Relaxed);
        self.server_read_only.store(false, Ordering::Relaxed);
        let _ = crate::as_own(OwnKind::ServerCheck, self.refresh_current_schema()).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), old.close()).await;
        Ok(())
    }

    /// The session was lost before a statement was sent: reconnect once
    /// (published as `Reconnected` / `ReconnectFailed`) and say so.
    async fn recover(&self) -> String {
        let name = self.profile().display_name();
        match Box::pin(self.replace_session(|_, _| {}, true)).await {
            Ok(()) => format!("Reconnected to {name}. Your last statement did not run; run it again."),
            Err(e) => format!("{SESSION_LOST}\nReconnecting failed: {e}"),
        }
    }

    // -----------------------------------------------------------------------
    // The gate and execution
    // -----------------------------------------------------------------------

    fn mode(&self) -> gate::Mode {
        let mut mode = gate::Mode::of(self.profile());
        // As set now (the terminal's Autocommit checkbox), not as connected;
        // an agent's run with its Autocommit off always confirms.
        mode.confirm_commits = self.confirms_now();
        mode.read_only |= self.agent_read_only();
        mode
    }

    /// Confirm commits for the statements sent next: the connection's as
    /// set now, or on for an agent's run with its Autocommit off.
    fn confirms_now(&self) -> bool {
        self.manual_commit.load(Ordering::Relaxed) || self.shared.confirms_commits()
    }

    /// Phase 19: the next statements are an agent's with its Autocommit
    /// off (`true`), or anyone's that follow the connection (`false`). The
    /// connection's setting and the user's runs are never changed by it.
    pub fn set_manual_commit(&self, on: bool) {
        self.manual_commit.store(on, Ordering::Relaxed);
    }

    /// The agent this session was opened for, if any (docs/AGENTS.md).
    pub fn agent(&self) -> Option<&crate::AgentSession> {
        self.agent.as_ref()
    }

    /// The reason the agent gave for what it runs next: shown on the
    /// Activity lines of that run. Nothing on a user's session.
    pub fn set_agent_reason(&self, reason: Option<&str>) {
        if let Some(tag) = &self.agent_tag {
            tag.set_reason(reason);
        }
    }

    /// The name the agent's session registered ("RaviBot", phase 17g): kept
    /// with every Activity and history row it makes from now on (a rename
    /// applies to later rows only). Nothing on a user's session.
    pub fn set_agent_name(&self, name: Option<&str>) {
        if let Some(tag) = &self.agent_tag {
            tag.set_agent_name(name);
        }
    }

    /// The code run step the agent's next statements belong to (phase 17f),
    /// kept with their Activity and history rows; `None` once the step (or
    /// the run) is over. Nothing on a user's session.
    pub fn set_code_step(&self, step: Option<crate::agents::code_runs::CodeStepRef>) {
        if let Some(tag) = &self.agent_tag {
            tag.set_code_step(step);
        }
    }

    /// The agent runs now, and its access makes that run read-only.
    fn agent_read_only(&self) -> bool {
        self.agent.as_ref().is_some_and(|a| a.read_only) && *self.runner.lock() == crate::Runner::Agent
    }

    /// Who runs the next input (phase 9): the agent's runs carry its access
    /// and its tag on Activity lines; the user's (typed or assisted) don't.
    /// No-op on a session that wasn't opened for an agent.
    pub fn set_runner(&self, runner: crate::Runner) {
        if self.agent.is_none() {
            return;
        }
        *self.runner.lock() = runner;
        if let Some(tag) = &self.agent_tag {
            tag.set_active(runner == crate::Runner::Agent);
        }
    }

    /// Who runs now.
    pub fn runner(&self) -> crate::Runner {
        *self.runner.lock()
    }

    /// Makes the server session's read-only state match the current runner
    /// (Postgres, MySQL; Oracle relies on the gate). Sent only between
    /// transactions: an open one keeps its state, and a read-only agent's
    /// run is refused then (see [`UserSession::agent_must_wait`]).
    pub(crate) async fn sync_server_read_only(&self) {
        let Some(agent) = &self.agent else { return };
        if !agent.read_only || self.profile().read_only || self.in_transaction() {
            return;
        }
        let want = self.agent_read_only();
        if want == self.server_read_only.load(Ordering::Relaxed) {
            return;
        }
        let sql = match (self.engine(), want) {
            (Engine::Postgres, true) => "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
            (Engine::Postgres, false) => "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            (Engine::MySql, true) => "SET SESSION TRANSACTION READ ONLY",
            (Engine::MySql, false) => "SET SESSION TRANSACTION READ WRITE",
            _ => return,
        };
        let backend = self.backend();
        let started = Instant::now();
        let mut sink = crate::stream::Sink::collect(0);
        let status = match backend.execute(sql, &[], &mut sink, None).await {
            Ok(crate::Exec::Error(e)) => Err(e),
            Ok(_) => {
                self.server_read_only.store(want, Ordering::Relaxed);
                Ok("set".to_string())
            }
            Err(e) => Err(format!("{e:#}")),
        };
        self.trace(Origin::Internal, sql, started, status);
    }

    /// A read-only agent's run while the user has a transaction open in
    /// this session: refused, so the agent never joins the user's writes.
    pub fn agent_must_wait(&self) -> bool {
        self.agent_read_only() && self.in_transaction()
    }

    /// Whether the session is lost and the profile waits for Reconnect.
    fn waits_for_reconnect(&self) -> bool {
        self.profile().reconnect == ReconnectMode::Manual && !self.actor.usable() && self.snapshot().link != Link::Closed
    }

    /// The one entry of every gated run, for this session: reads the session
    /// as the gate sees it, checks the caller's epoch, asks
    /// [`gate::evaluate`], and checks or issues the confirmation token
    /// (this session's `TokenBook`).
    pub(crate) async fn gated_run(&self, source: gate::Source, statements: &[String], req: RunRequest) -> Result<Epoch, GateStop> {
        let name = self.profile().display_name();
        let first = statements.first().map(String::as_str).unwrap_or_default();
        let state = self.actor.gate_state();
        let hash = session::script_hash(statements);
        // Consumed whenever presented, valid or not.
        let covered = req.token.and_then(|t| self.actor.take_token(t, hash, source, state));
        if let Some(expected) = req.expect_epoch
            && expected != state.epoch
        {
            let reason = RefuseReason::SessionReplaced { expected, current: state.epoch };
            let message = gate::session_replaced_message(&name, req.expect_txn);
            return Err(self.refused(Refusal { reason, statement: first.to_string(), message }));
        }
        if source != gate::Source::Internal && self.waits_for_reconnect() {
            return Err(self.refused(gate::refuse(RefuseReason::SessionLost, first, &name)));
        }
        if source != gate::Source::Internal {
            if self.agent_must_wait() {
                return Err(self.refused(gate::refuse(RefuseReason::AgentWaits, first, &name)));
            }
            self.sync_server_read_only().await;
        }
        match gate::evaluate(self.mode(), self.engine(), gate::prefs(), state, source, statements, &name) {
            gate::Verdict::Allow => Ok(state.epoch),
            gate::Verdict::Refuse(r) => Err(self.refused(r)),
            gate::Verdict::Confirm(reasons) => {
                if let Some(covered) = covered
                    && reasons.iter().all(|r| covered.contains(r))
                {
                    let kinds: Vec<&str> = reasons.iter().map(Reason::kind).collect();
                    self.tracer.record(Origin::Internal, &format!("-- confirmed: {}", kinds.join(", ")), Instant::now(), Ok("confirmed".into()));
                    Ok(state.epoch)
                } else {
                    let token = self.actor.issue_token(hash, source, reasons.clone(), state);
                    Err(GateStop::Confirm(Confirmation { reasons, token }))
                }
            }
        }
    }

    /// Logs a refusal once, as the user's statement, and stops the run.
    fn refused(&self, mut r: Refusal) -> GateStop {
        // A write refused only because of the agent's access says so.
        if let Some(agent) = &self.agent
            && self.agent_read_only()
            && !self.profile().read_only
            && matches!(r.reason, RefuseReason::ReadOnly | RefuseReason::ReadOnlySwitch)
        {
            r.message = agent.read_only_message();
        }
        self.tracer.record(Origin::User, &r.statement, Instant::now(), Err(r.message.clone()));
        GateStop::Refused(r)
    }

    /// Runs one statement on the session, feeding rows to `sink`, reports
    /// it to the session (which tracks the transaction and the link), and
    /// logs it with `origin`. Text from the user (`source` not Internal) is
    /// checked by the gate again right before it is sent, and wrapped as
    /// [`gate::guard`] says. In an owned run whose handle was dropped,
    /// nothing more is sent but a guard's closing ROLLBACK.
    pub(crate) async fn exec(
        &self,
        input: Stmt<'_>,
        sink: &mut stream::Sink<'_>,
        origin: Origin,
        source: gate::Source,
        purpose: session::Purpose,
    ) -> Executed {
        debug_assert!(input.bound.is_none() || source == gate::Source::Generated, "binds only on generated statements");
        // Oracle has no LIMIT (decision 13): a query the user typed (a query
        // tab's statement, selection or script, a terminal's statement) that
        // ends in one is sent with the row-limiting clause (12c+); the result
        // says what ran, History keeps the typed text, and an error's
        // "line L, column C" points into the typed text. Never Jnana's own
        // statements (table preview, paging, metadata).
        if source == gate::Source::Typed
            && origin == Origin::User
            && input.bound.is_none()
            && input.typed.is_none()
            && self.engine() == Engine::Oracle
            && let Some(rw) =
                crate::console::limit::oracle_limit(input.text, crate::console::limit::major_version(&self.server_info().version))
        {
            let typed = input.text;
            let sent = Stmt { text: &rw.sql, bound: None, typed: Some(typed) };
            let mut r = Box::pin(self.exec(sent, sink, origin, source, purpose)).await;
            if let StreamOutcome::Error(e) | StreamOutcome::Unknown(e) = &mut r.outcome {
                *e = rw.map_error(e, typed);
            }
            r.note = Some(match r.note.take() {
                Some(n) => format!("{}\n{n}", rw.note),
                None => rw.note,
            });
            return r;
        }
        if origin == Origin::User && purpose == session::Purpose::Statement {
            self.follow_confirm_commits().await;
        }
        let stmt = input.text;
        let started = Instant::now();
        let engine = self.engine();
        let class = safety::classify(stmt, engine);
        let name = self.profile().display_name();
        // A rewrite of what was typed (the LIMIT above, a terminal's
        // bind-variable block): what was sent, for the result.
        let rewritten = input.typed.filter(|t| t.trim() != stmt.trim()).map(|_| stmt.to_string());
        // History: a user statement (not one Jnana generated) is recorded;
        // a read's result is captured within the limits when the
        // connection keeps results.
        let recorded = origin == Origin::User && UNRECORDED.try_with(|_| ()).is_err();
        if recorded
            && class == StatementClass::Read
            && let Some(limits) = self.shared.result_capture_limits()
        {
            sink.start_capture(limits.max_result_rows, limits.max_result_bytes);
        }
        // An end (`Purpose::End`) that found its transaction already ended.
        let mut end_gone = false;
        let mut note = None;
        // What became of the statement when the link dropped under it, and
        // who stopped it (Activity's row; the drift note is added below).
        let mut said = crate::Said::default();
        let mut sent = false;
        let closing_guard = purpose == session::Purpose::Guard && sql::first_keyword(stmt) == "ROLLBACK";
        if !closing_guard && !Self::run_may_send() {
            // The handle was dropped: nothing is sent or logged.
            return Executed {
                outcome: StreamOutcome::Error(crate::RUN_STOPPED.into()),
                elapsed: Duration::ZERO,
                kind: Some(ErrorKind::Refused),
                end_gone,
                note,
                sent,
                rewritten: None,
            };
        }
        let refusal = if source == gate::Source::Internal {
            None
        } else {
            gate::refusal_for(self.mode(), engine, source, self.in_transaction(), stmt, &name)
        };
        let (outcome, kind) = if let Some(r) = refusal {
            (StreamOutcome::Error(r.message), Some(ErrorKind::Refused))
        } else if !self.actor.usable() {
            if self.profile().reconnect == ReconnectMode::Manual {
                (StreamOutcome::Error(gate::session_lost_message(&name)), Some(ErrorKind::SessionLost))
            } else {
                // Lost earlier (keep-alive or a failed statement): reconnect
                // once now, but never run the statement on the new session.
                let msg = self.recover().await;
                (StreamOutcome::Error(msg), Some(ErrorKind::SessionLost))
            }
        } else {
            let in_txn = self.in_transaction();
            let guard = if source == gate::Source::Internal {
                gate::Guard::None
            } else {
                gate::guard(self.mode(), engine, gate::guard_class(stmt, class), in_txn)
            };
            let (before, after) = gate::guard_statements(guard, engine);
            let opened = match before {
                Some(b) => {
                    let purpose = if guard == gate::Guard::ReadTxn { session::Purpose::Guard } else { session::Purpose::Statement };
                    let mut s = stream::Sink::collect(0);
                    let r = Box::pin(self.exec(Stmt::from(b), &mut s, Origin::Internal, gate::Source::Internal, purpose)).await;
                    match r.outcome {
                        StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err((e, r.kind)),
                        _ => Ok(()),
                    }
                }
                None => Ok(()),
            };
            match opened {
                // The guard failed: the statement was not sent.
                Err((e, kind)) => (StreamOutcome::Error(e), kind.or(Some(ErrorKind::Server))),
                // Dropped between the guard and the statement: only the
                // guard's ROLLBACK goes out.
                Ok(()) if !Self::run_may_send() => {
                    if let Some(a) = after
                        && self.actor.usable()
                    {
                        let mut s = stream::Sink::collect(0);
                        let _ = Box::pin(self.exec(Stmt::from(a), &mut s, Origin::Internal, gate::Source::Internal, session::Purpose::Guard)).await;
                    }
                    return Executed {
                        outcome: StreamOutcome::Error(crate::RUN_STOPPED.into()),
                        elapsed: started.elapsed(),
                        kind: Some(ErrorKind::Refused),
                        end_gone,
                        note,
                        sent,
                        rewritten: None,
                    };
                }
                Ok(()) => {
                    // The transaction Jnana's own BEGIN just opened for this
                    // statement alone.
                    let guard_txn = if guard == gate::Guard::Begin {
                        self.snapshot().txn.filter(|t| t.opened_by == session::TxnOrigin::Confirming).map(|t| t.id)
                    } else {
                        None
                    };
                    let (outcome, kind) = self.send(input, sink, class, origin, purpose, &mut end_gone, &mut said).await;
                    // `send` refuses (sends nothing) on a replaced session.
                    sent = kind != Some(ErrorKind::Refused);
                    if let Some(a) = after
                        && self.actor.usable()
                    {
                        let mut s = stream::Sink::collect(0);
                        let _ = Box::pin(self.exec(Stmt::from(a), &mut s, Origin::Internal, gate::Source::Internal, session::Purpose::Guard)).await;
                    }
                    // The statement failed (the server said so) and nothing
                    // was written in that transaction: it ends now instead of
                    // waiting for Commit (it could only roll back).
                    if let Some(id) = guard_txn
                        && sent
                        && matches!(outcome, StreamOutcome::Error(_))
                        && self.actor.usable()
                        && self.snapshot().txn.is_some_and(|t| {
                            guard_rollback_due(t.id == id, t.opened_by, t.writes.len(), t.writes.uncounted())
                        })
                        && Box::pin(self.send_end(id, session::TxnEnd::Rollback(RollbackCause::Failed), Origin::Internal)).await.is_ok()
                    {
                        note = Some(GUARD_ROLLED_BACK.to_string());
                    }
                    if kind.is_none()
                        && source != gate::Source::Internal
                        && matches!(class, StatementClass::Session | StatementClass::Transaction)
                    {
                        // A setting that can't be checked or restored stops
                        // the run: the script never sends its next statement.
                        match self.recheck_safety().await {
                            Ok(n) => {
                                note = n;
                                (outcome, kind)
                            }
                            Err(problem) => (StreamOutcome::Error(problem), Some(ErrorKind::SessionLost)),
                        }
                    } else {
                        (outcome, kind)
                    }
                }
            }
        };
        let elapsed = started.elapsed();
        if origin == Origin::User {
            self.last_warnings.store(sink.warnings(), Ordering::Relaxed);
            // Copied: a query tab's run hands them on in its summary.
            *self.last_notices.lock() = sink.notices().to_vec();
            if self.engine() == Engine::Oracle && kind.is_none() {
                let up = stmt.to_ascii_uppercase();
                if up.contains("DBMS_OUTPUT.DISABLE") {
                    self.output_enabled.store(false, Ordering::Relaxed);
                    self.output_off_by_user.store(true, Ordering::Relaxed);
                } else if up.contains("DBMS_OUTPUT.ENABLE") {
                    self.output_enabled.store(true, Ordering::Relaxed);
                    self.output_off_by_user.store(false, Ordering::Relaxed);
                }
            }
        }
        if let Some(n) = sink.take_note() {
            note = Some(match note.take() {
                Some(other) => format!("{n}\n{other}"),
                None => n,
            });
        }
        let status = match &outcome {
            StreamOutcome::Rows { count, truncated } => Ok(format!(
                "{count} row{}{}",
                if *count == 1 { "" } else { "s" },
                if *truncated { " (limit reached)" } else { "" }
            )),
            StreamOutcome::Affected(n) => Ok(format!("{n} affected")),
            // Activity shows the error without the driver's POSITION line.
            StreamOutcome::Error(e) => Err(crate::error::without_position(e).into_owned()),
            // History and Activity keep it unknown, never "failed" alone.
            StreamOutcome::Unknown(e) => Err(format!("Outcome unknown: {}", crate::error::without_position(e))),
        };
        let schema_may_have_changed =
            origin == Origin::User && status.is_ok() && sql::may_change_session_schema(stmt, engine);
        if recorded {
            let captured = sink.take_capture();
            // A LIMIT rewrite's error, with its position in the typed text.
            let typed_status: Option<Result<String, String>> = match (&status, input.typed) {
                (Err(e), Some(typed)) if engine == Engine::Oracle => crate::console::limit::oracle_limit(
                    typed,
                    crate::console::limit::major_version(&self.server_info().version),
                )
                .map(|rw| Err(rw.map_error(e, typed))),
                _ => None,
            };
            self.shared.record_history(
                input.typed.unwrap_or(stmt),
                class,
                elapsed,
                &outcome,
                typed_status.as_ref().unwrap_or(&status),
                captured,
                sink.columns(),
                self.current_schema(),
                crate::current_run_agent().or_else(|| self.agent_tag.as_ref().and_then(|t| t.active_note())),
            );
        }
        // The user's statement row carries what the server said about it
        // (also when it failed); a query tab's run reads them back from
        // the sink for its summary.
        // Jnana's own words about it, kept apart from the server's notices:
        // what the dropped link left of it, else the drift note; who stopped it.
        if said.note.is_none() {
            said.note = note.clone().map(crate::drift_note);
        }
        let output_read = if origin == Origin::User && purpose == session::Purpose::Statement {
            let (notices, output_read) = self.statement_notices(stmt, sink, sent).await;
            sink.set_notices(notices.clone());
            self.tracer.record_noted(origin, stmt, input.bound, elapsed, status, notices, said);
            output_read
        } else {
            self.tracer.record_noted(origin, stmt, input.bound, started.elapsed(), status, Vec::new(), said);
            None
        };
        // Logged after the statement whose output it read.
        if let Some((took, status)) = output_read {
            self.tracer.record_with_notices(Origin::Internal, "-- read DBMS_OUTPUT", None, took, status, Vec::new());
        }
        if schema_may_have_changed {
            // Logged after the statement that caused it.
            let _ = self.refresh_current_schema().await;
        }
        Executed { outcome, elapsed, kind, end_gone, note, sent, rewritten: if sent { rewritten } else { None } }
    }

    /// Sends `stmt` on the backend and reports it to the session. A failure
    /// on a dead link is the run's loss: the statement may or may not have
    /// taken effect ([`StreamOutcome::Unknown`]), and the session is told
    /// what was in flight.
    async fn send(
        &self,
        input: Stmt<'_>,
        sink: &mut stream::Sink<'_>,
        class: StatementClass,
        origin: Origin,
        purpose: session::Purpose,
        end_gone: &mut bool,
        said: &mut crate::Said,
    ) -> (StreamOutcome, Option<ErrorKind>) {
        let stmt = input.text;
        let binds = input.bound.map(|b| b.binds.as_slice()).unwrap_or(&[]);
        let engine = self.engine();
        let caps = engine.capabilities();
        let in_txn = self.snapshot().txn.map(|t| t.id);
        // A run the gate approved runs only on the session it approved it
        // for: checked with the backend's pick, under the session's lock.
        let approved = APPROVED.try_with(|e| *e).ok();
        // Whether it commits the open transaction, known before it is sent:
        // a session that ends under it (lost, closed) then reports the
        // transaction's outcome unknown, never rolled back.
        let commits = (in_txn.is_some()
            && purpose != session::Purpose::Guard
            && crate::statement_commits(session::TxnStep::with(stmt, engine, self.autocommit_off()), purpose))
        .then(|| stmt.trim().to_string());
        let Some((run, epoch, backend)) = self.actor.start_run(approved, commits, || self.backend()) else {
            let name = self.profile().display_name();
            return (StreamOutcome::Error(gate::session_replaced_message(&name, None)), Some(ErrorKind::Refused));
        };
        // Reports the run finished if this future is dropped midway.
        let mut guard = session::RunGuard::new(&self.actor, run);
        let closing_guard = purpose == session::Purpose::Guard && sql::first_keyword(stmt) == "ROLLBACK";
        if !RUN.try_with(|r| r.statement_started(run, closing_guard)).unwrap_or(true) {
            // Dropped since the last check: nothing is sent.
            return (StreamOutcome::Error(crate::RUN_STOPPED.into()), Some(ErrorKind::Refused));
        }
        // Oracle has no session statement timeout: cancel from here, through
        // the control lane (only its timer is ever aborted).
        let watchdog = match (caps.server_statement_timeout, self.profile().statement_timeout) {
            (false, Some(limit)) => {
                let me = self.shared.session(self.id);
                Some(tokio::spawn(async move {
                    tokio::time::sleep(limit).await;
                    if let Some(me) = me {
                        me.timeout_cancel(run).await;
                    }
                }))
            }
            _ => None,
        };
        let early_stop = if !caps.cancels_early_stop || (caps.cancel_aborts_txn && in_txn.is_some()) {
            // Cancelling inside a transaction would abort it: drained instead.
            None
        } else {
            Some(self.canceller())
        };
        // A cancel that can't reach the server (Esc, or the run's handle
        // dropped) stops the wait: the statement is left to the server and
        // the session's link is treated as lost (below).
        let stop = crate::run::RUN.try_with(Arc::clone).ok();
        let exec = match &stop {
            Some(r) => tokio::select! {
                biased;
                e = backend.execute(stmt, binds, sink, early_stop.as_ref()) => Some(e),
                () = r.stop_wanted(run) => None,
            },
            None => Some(backend.execute(stmt, binds, sink, early_stop.as_ref()).await),
        };
        if let Some(w) = watchdog {
            w.abort();
        }
        let gave_up = exec.is_none();
        if gave_up {
            // Its socket goes now (half a reply is all it would read).
            let b = backend.clone();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(2), b.close()).await;
            });
        }
        sink.flush().await;
        let outcome = match exec {
            Some(Ok(Exec::Rows)) => StreamOutcome::Rows { count: sink.row_count(), truncated: sink.truncated() },
            Some(Ok(Exec::Affected(n))) => StreamOutcome::Affected(n),
            Some(Ok(Exec::Error(e))) => StreamOutcome::Error(e),
            Some(Err(e)) => StreamOutcome::Error(format!("{e:#}")),
            None => StreamOutcome::Error(cancel_unreached_message(&self.profile().display_name())),
        };
        let failed = matches!(outcome, StreamOutcome::Error(_));
        // A failure on a link that no longer answers is the link's loss. The
        // check is bounded: a dead link that is not yet closed never holds
        // the run.
        let lost = gave_up
            || (failed && !tokio::time::timeout(PING_AFTER_FAILURE, backend.ping()).await.unwrap_or(false));
        // MySQL: the statement's warnings, read now. Any query Jnana sends
        // after it (the autocommit read, the transaction check) may replace
        // the server's list, and a failed one puts its own error there.
        // (As `last_warnings`: every user statement replaces them.)
        if engine == Engine::MySql && origin == Origin::User {
            let rows = if sink.warnings() > 0 && !lost {
                match self.session_rows("SHOW WARNINGS").await {
                    Ok(rs) => (0..rs.row_count())
                        .map(|i| {
                            let cell = |c: usize| rs.cell(i, c).unwrap_or_default().to_string();
                            (cell(0), cell(1), cell(2))
                        })
                        .collect(),
                    Err(_) => Vec::new(),
                }
            } else {
                Vec::new()
            };
            *self.warning_rows.lock() = rows;
        }
        guard.disarm();
        // Who asked to stop it, if it didn't complete: a statement that
        // finished before the cancel took is not "stopped".
        if failed || gave_up {
            said.cancelled_by = RUN.try_with(|r| r.stopped_by(run)).ok().flatten();
        }
        let _ = RUN.try_with(|r| r.statement_ended());
        let autocommit_off = self.autocommit_off();
        let mut step = session::TxnStep::with(stmt, engine, autocommit_off);
        // MySQL: a SET of the session's autocommit (typed, or Jnana's
        // restore after one): the server says what it is now. Turning it on
        // with a transaction open committed that transaction.
        if engine == Engine::MySql && !failed && crate::engine::mysql::dialect::autocommit_set(stmt).is_some() {
            match self.session_row("SELECT @@session.autocommit").await {
                Ok(row) => {
                    let on = row.first().cloned().flatten().is_some_and(|v| v.trim() != "0");
                    *self.autocommit_on.lock() = Some(on);
                    if autocommit_off && on && in_txn.is_some() {
                        step = session::TxnStep::Commits;
                        sink.set_note(AUTOCOMMIT_COMMITTED.into());
                    }
                }
                // Unknown: the next statement's own step still applies;
                // the link check below sets a dead session aside.
                Err(_) => {}
            }
        }
        // Phase 14n: what the server says about the transaction now.
        let server = if lost || !session::ServerTxn::worth_asking(class, step, purpose, in_txn.is_some()) {
            None
        } else {
            self.server_txn().await
        };
        let statement = match input.bound {
            // Writes and refusals show the values, not bare placeholders.
            Some(b) => b.logged(engine, self.literal_style()),
            // As typed, when the console wrapped it (a bind-variable block).
            None => input.typed.unwrap_or(stmt).trim().to_string(),
        };
        let applied = self.actor.apply(session::Input::StatementFinished {
            run,
            statement,
            class,
            step,
            origin,
            purpose,
            ok: !failed,
            // A write with RETURNING comes back as rows: those it changed.
            rows_changed: match &outcome {
                StreamOutcome::Affected(n) => *n,
                StreamOutcome::Rows { count, .. } if matches!(class, StatementClass::Write) => *count as u64,
                _ => 0,
            },
            server_rolled_back: matches!(&outcome, StreamOutcome::Error(e)
                if !lost && (sql::server_rolled_back(engine, e)
                    || (step == session::TxnStep::Commits && sql::failed_commit_rolled_back(engine, e)))),
            server,
        });
        *end_gone = applied.gone;
        // The transaction it ran in (Activity marks its rows with that
        // transaction's fate later): the one open when it was sent, else
        // the one it opened.
        said.txn = crate::statement_txn(in_txn, self.snapshot().txn.map(|t| t.id));
        match outcome {
            StreamOutcome::Error(e) if lost => {
                let in_flight = (purpose != session::Purpose::Guard).then(|| in_flight_of(stmt, step, purpose, in_txn));
                said.note = in_flight.as_ref().map(crate::lost_note);
                let applied = self.actor.apply(session::Input::LinkLost { in_flight, epoch });
                if applied.actions.contains(&session::Action::Reconnect) {
                    // Published as Reconnected / ReconnectFailed; the
                    // statement is never re-run. After a cancel that could
                    // not reach the server, the reconnect runs on its own:
                    // the user who pressed Esc isn't held by it.
                    match self.shared.session(self.id).filter(|_| gave_up) {
                        Some(me) => {
                            tokio::spawn(async move {
                                let _ = Box::pin(me.replace_session(|_, _| {}, true)).await;
                            });
                        }
                        None => {
                            let _ = Box::pin(self.replace_session(|_, _| {}, true)).await;
                        }
                    }
                }
                // Said plainly: the link went while the statement ran.
                let e = if gave_up {
                    e
                } else {
                    format!(
                        "The connection to {} was lost while the statement ran: it may or may not have run.\n{e}",
                        self.profile().display_name()
                    )
                };
                if purpose == session::Purpose::Guard {
                    (StreamOutcome::Error(e), Some(ErrorKind::SessionLost))
                } else {
                    (StreamOutcome::Unknown(e), Some(ErrorKind::OutcomeUnknown))
                }
            }
            StreamOutcome::Error(e) => (StreamOutcome::Error(e), Some(ErrorKind::Server)),
            ok => (ok, None),
        }
    }

    /// The Oracle statement timeout ran out for `run`: cancel it through the
    /// control lane, or say once that it cannot.
    async fn timeout_cancel(&self, run: session::RunId) {
        match self.cancel_running(run).await {
            Err(CancelError::Unavailable(_)) => {
                if !self.timeout_warned.swap(true, Ordering::SeqCst) {
                    self.tracer.record(
                        Origin::Internal,
                        "-- statement timeout: cancel unavailable",
                        Instant::now(),
                        Err("cancel unavailable".into()),
                    );
                }
            }
            _ => {}
        }
    }

    /// After a user statement that changes session or transaction
    /// settings, on a read-only or MySQL confirm-commits connection: checks
    /// the server still holds the safety settings, and turns a setting back
    /// on (logged as Internal) when the statement turned it off. Returns
    /// the note for that statement. `Err` sets the session aside as lost.
    async fn recheck_safety(&self) -> Result<Option<String>, String> {
        let version = self.server_info().version;
        let read = |check: &'static str| async move {
            self.session_row(check).await.map(|row| row.first().cloned().flatten().unwrap_or_default()).map_err(|e| format!("{e:#}"))
        };
        for check in safety::safety_checks(self.profile(), &version) {
            let value = match read(check.sql).await {
                Ok(v) => v,
                Err(e) => return Err(self.set_aside(safety::recheck_failed_message(&e))),
            };
            if value.trim().eq_ignore_ascii_case(check.expect) {
                continue;
            }
            let mut sink = stream::Sink::collect(0);
            let r = Box::pin(self.exec(Stmt::from(check.restore), &mut sink, Origin::Internal, gate::Source::Internal, session::Purpose::Statement)).await;
            let restored = match r.outcome {
                StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err(e),
                _ => match read(check.sql).await {
                    Ok(v) if v.trim().eq_ignore_ascii_case(check.expect) => Ok(()),
                    Ok(v) => Err(format!("it still reads {}", v.trim())),
                    Err(e) => Err(e),
                },
            };
            return match restored {
                Ok(()) => Ok(Some(safety::drift_message(&check).to_string())),
                Err(e) => Err(self.set_aside(safety::restore_failed_message(&check, &e))),
            };
        }
        Ok(None)
    }

    /// Treats the session as lost after a safety check failed. Returns `message`.
    fn set_aside(&self, message: String) -> String {
        let (epoch, ()) = self.actor.current(|| ());
        let _ = self.actor.apply(session::Input::LinkLost { in_flight: None, epoch });
        message
    }

    async fn run_one(&self, stmt: &str, row_limit: usize, origin: Origin, source: gate::Source) -> StatementResult {
        self.run_stmt(Stmt::from(stmt), row_limit, origin, source).await
    }

    async fn run_stmt(&self, input: Stmt<'_>, row_limit: usize, origin: Origin, source: gate::Source) -> StatementResult {
        self.run_stmt_all(input, row_limit, origin, source).await.0
    }

    /// [`UserSession::run_stmt`], with what the statement returned after
    /// its first result (MySQL: a CALL's further result sets, its closing
    /// OK, an error part-way), in order, each as a result of `stmt`.
    async fn run_stmt_all(
        &self,
        input: Stmt<'_>,
        row_limit: usize,
        origin: Origin,
        source: gate::Source,
    ) -> (StatementResult, Vec<StatementResult>) {
        let stmt = input.text;
        let mut sink = stream::Sink::collect(row_limit);
        let r = self.exec(input, &mut sink, origin, source, session::Purpose::Statement).await;
        let warnings = sink.warnings();
        let more = sink.take_more();
        let outcome = match r.outcome {
            StreamOutcome::Rows { .. } => Outcome::Rows(sink.into_result_set()),
            StreamOutcome::Affected(n) => Outcome::Affected(n),
            StreamOutcome::Error(e) => Outcome::Error(e),
            StreamOutcome::Unknown(e) => Outcome::Unknown(e),
        };
        let kind = self.engine().dialect().statement_kind(stmt);
        let last = more.len().saturating_sub(1);
        let more = more
            .into_iter()
            .enumerate()
            .map(|(i, m)| {
                let (outcome, error_kind) = match m {
                    stream::More::Rows(rs) => (Outcome::Rows(rs), None),
                    // Every OK but the last ends an empty result set.
                    stream::More::Done(_) if i < last => (Outcome::Rows(crate::ResultSet::default()), None),
                    stream::More::Done(n) => (Outcome::Affected(n), None),
                    stream::More::Error(e) => (Outcome::Error(e), Some(ErrorKind::Server)),
                };
                StatementResult { sql: stmt.to_string(), outcome, elapsed: r.elapsed, error_kind, note: None, kind, warnings: 0, sent: None }
            })
            .collect();
        let first = StatementResult {
            sql: stmt.to_string(),
            outcome,
            elapsed: r.elapsed,
            error_kind: r.kind,
            note: r.note,
            kind,
            warnings,
            sent: r.rewritten,
        };
        (first, more)
    }

    /// Runs a script, delivering results as they arrive: for each statement
    /// `Started`, then `Columns` and `Rows` chunks, then `Done`. Stops at the
    /// first error. The whole script passes the gate first.
    pub(crate) async fn stream_as(
        &self,
        source: gate::Source,
        script: &str,
        row_limit: usize,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Gated<()> {
        let statements = sql::split_statements(script, self.engine());
        let approved = match self.gated_run(source, &statements, req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        APPROVED
            .scope(approved, async move {
                for (i, stmt) in statements.into_iter().enumerate() {
                    if !Self::run_may_send() {
                        break;
                    }
                    if tx.send(StreamEvent::Started { stmt: i, sql: stmt.clone() }).await.is_err() {
                        break;
                    }
                    let mut sink = stream::Sink::stream(row_limit, &tx, i).reading_output();
                    let r = RUN_STATEMENT
                        .scope(i, self.exec(Stmt::from(&stmt), &mut sink, Origin::User, source, session::Purpose::Statement))
                        .await;
                    let failed = matches!(r.outcome, StreamOutcome::Error(_) | StreamOutcome::Unknown(_));
                    // Read by `exec` right after the statement, before the
                    // next one can raise its own; its Activity row has them.
                    let notices = sink.take_notices();
                    let summary = StreamSummary {
                        notices,
                        kind: self.engine().dialect().statement_kind(&stmt),
                        sql: stmt,
                        outcome: r.outcome,
                        elapsed: r.elapsed,
                        first_rows_after: sink.first_rows_after(),
                        error_kind: r.kind,
                        note: r.note,
                        sent: r.sent,
                    };
                    if tx.send(StreamEvent::Done { stmt: i, summary }).await.is_err() || failed {
                        break;
                    }
                }
            })
            .await;
        Gated::Ran(())
    }

    pub(crate) async fn script_as(&self, source: gate::Source, script: &str, row_limit: usize, req: RunRequest) -> Gated<Vec<StatementResult>> {
        let statements = sql::split_statements(script, self.engine());
        let approved = match self.gated_run(source, &statements, req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        let results = APPROVED
            .scope(approved, async move {
                let mut results = Vec::with_capacity(statements.len());
                for (i, stmt) in statements.into_iter().enumerate() {
                    if !Self::run_may_send() {
                        break;
                    }
                    let r = RUN_STATEMENT.scope(i, self.run_one(&stmt, row_limit, Origin::User, source)).await;
                    let failed = matches!(r.outcome, Outcome::Error(_) | Outcome::Unknown(_));
                    results.push(r);
                    if failed {
                        break;
                    }
                }
                results
            })
            .await;
        Gated::Ran(results)
    }

    pub(crate) async fn statement_at(
        &self,
        src: &str,
        cursor: usize,
        row_limit: usize,
        req: RunRequest,
    ) -> Gated<Option<(Range<usize>, StatementResult)>> {
        let Some(range) = sql::statement_at(src, cursor, self.engine()) else { return Gated::Ran(None) };
        let stmt = src[range.clone()].trim().to_string();
        let approved = match self.gated_run(gate::Source::Typed, std::slice::from_ref(&stmt), req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        let result = APPROVED.scope(approved, self.run_one(&stmt, row_limit, Origin::User, gate::Source::Typed)).await;
        Gated::Ran(Some((range, result)))
    }

    /// The server's plan for one statement, through the gate
    /// ([`gate::Source::Explain`]); logged as the user's statement, kept out
    /// of History. Oracle's `EXPLAIN PLAN` runs on the metadata lane (a
    /// `Now` job that is never shared).
    pub(crate) async fn explain(&self, sql_text: &str, analyze: bool, req: RunRequest) -> Result<Gated<Plan>> {
        let mut stmts = sql::split_statements(sql_text, self.engine());
        if stmts.len() != 1 {
            anyhow::bail!("Explain needs exactly one statement, got {}.", stmts.len());
        }
        let stmt = stmts.remove(0);
        let source = gate::Source::Explain { analyze };
        let approved = match self.gated_run(source, std::slice::from_ref(&stmt), req).await {
            Ok(epoch) => epoch,
            Err(stop) => return Ok(stop.into_gated()),
        };
        let mariadb = self.server_info().version.starts_with("MariaDB");
        let dialect = self.engine().dialect();
        if analyze && !self.engine().capabilities().explain_analyze {
            anyhow::bail!(gate::ANALYZE_UNAVAILABLE);
        }
        let Some(explain_sql) = dialect.explain_sql(&stmt, analyze, mariadb) else {
            // Planned through the catalog (Oracle's PLAN_TABLE).
            let plan = self.shared.oracle_explain(&stmt, self.current_schema());
            // A dropped run stops waiting (its ticket withdraws or drains),
            // so the run lock is not held behind the metadata queue.
            let dropped = async {
                match RUN.try_with(|r| r.clone()) {
                    Ok(run) => run.wait_dropped().await,
                    Err(_) => std::future::pending().await,
                }
            };
            return tokio::select! {
                p = plan => p.map(|p| Gated::Ran((*p).clone())).map_err(|e| anyhow::anyhow!(e)),
                () = dropped => anyhow::bail!(crate::RUN_STOPPED),
            };
        };
        let r = APPROVED.scope(approved, UNRECORDED.scope((), self.run_one(&explain_sql, 10_000, Origin::User, source))).await;
        let raw = match r.outcome {
            Outcome::Rows(rs) => (0..rs.row_count()).filter_map(|i| rs.cell(i, 0)).collect::<Vec<_>>().join("\n"),
            Outcome::Affected(_) => anyhow::bail!("The server returned no plan."),
            Outcome::Error(e) | Outcome::Unknown(e) => anyhow::bail!(e),
        };
        dialect.parse_plan(&raw, analyze, mariadb)
        .map(Gated::Ran)
    }

    /// Runs the user's session settings the last reconnect did not restore
    /// again, each through the gate as generated SQL. Refused as a whole
    /// when the session moved past `epoch`. Clears `not_restored` once done.
    pub async fn replay_settings(&self, epoch: Epoch, req: RunRequest) -> Gated<Vec<StatementResult>> {
        let _lock = self.run_lock.lock().await;
        let snap = self.snapshot();
        let name = self.profile().display_name();
        let first = snap.not_restored.first().cloned().unwrap_or_default();
        if snap.epoch != epoch {
            let reason = RefuseReason::SessionReplaced { expected: epoch, current: snap.epoch };
            return Gated::Refused(Refusal { reason, statement: first, message: gate::session_replaced_message(&name, None) });
        }
        let mut results = Vec::with_capacity(snap.not_restored.len());
        for stmt in snap.not_restored {
            let req = RunRequest { expect_epoch: req.expect_epoch.or(Some(epoch)), tab: req.tab, ..RunRequest::default() };
            let tab = req.tab;
            match self.gated_run(gate::Source::Generated, std::slice::from_ref(&stmt), req).await {
                Ok(approved) => results.push(
                    crate::RUN_TAB
                        .scope(
                            tab,
                            APPROVED.scope(approved, UNRECORDED.scope((), self.run_one(&stmt, 0, Origin::User, gate::Source::Generated))),
                        )
                        .await,
                ),
                Err(GateStop::Refused(r)) if matches!(r.reason, RefuseReason::SessionReplaced { .. } | RefuseReason::SessionLost) => {
                    return Gated::Refused(r);
                }
                Err(GateStop::Refused(r)) => results.push(StatementResult {
                    kind: self.engine().dialect().statement_kind(&stmt),
                    sql: stmt,
                    outcome: Outcome::Error(r.message),
                    elapsed: Duration::ZERO,
                    error_kind: Some(ErrorKind::Refused),
                    note: None,
                    warnings: 0,
                    sent: None,
                }),
                // Settings never need a question; a bug if they do.
                Err(GateStop::Confirm(c)) => {
                    debug_assert!(false, "a replayed setting asked for a confirmation: {:?}", c.reasons);
                    results.push(StatementResult {
                        kind: self.engine().dialect().statement_kind(&stmt),
                        sql: stmt,
                        outcome: Outcome::Error("This setting needs a confirmation, so it was not run.".into()),
                        elapsed: Duration::ZERO,
                        error_kind: Some(ErrorKind::Refused),
                        note: None,
                        warnings: 0,
                        sent: None,
                    });
                }
            }
        }
        self.actor.apply(session::Input::ReplayedSettings { epoch });
        Gated::Ran(results)
    }

    /// The user dismissed the settings `epoch`'s reconnect did not restore.
    pub fn dismiss_not_restored(&self, epoch: Epoch) {
        self.actor.apply(session::Input::DismissNotRestored { epoch });
    }

    // -----------------------------------------------------------------------
    // Transactions
    // -----------------------------------------------------------------------

    /// Commits transaction `txn` of this session (`COMMIT`, logged as a
    /// user statement). [`TxnError::Gone`], with nothing sent, when `txn` is
    /// not this session's open transaction (it ended, is ending, or belongs
    /// to another session). Waits for a run of the session to finish.
    pub async fn commit(&self, txn: TxnId) -> Result<(), TxnError> {
        let _lock = self.run_lock.lock().await;
        // The strip's button, not a statement typed: Activity, not History.
        UNRECORDED.scope((), self.end_txn(txn, session::TxnEnd::Commit, Origin::User)).await
    }

    /// Rolls back transaction `txn` of this session (`ROLLBACK`).
    pub async fn rollback(&self, txn: TxnId) -> Result<(), TxnError> {
        let _lock = self.run_lock.lock().await;
        // The strip's button, not a statement typed: Activity, not History.
        UNRECORDED.scope((), self.end_txn(txn, session::TxnEnd::Rollback(RollbackCause::User), Origin::User)).await
    }

    /// Asks the session to end `txn`, then sends the statement. The caller
    /// holds the run lock.
    async fn end_txn(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        let input = match end {
            session::TxnEnd::Commit => session::Input::Commit { txn },
            session::TxnEnd::Rollback(cause) => session::Input::Rollback { txn, cause },
        };
        let applied = self.actor.apply(input);
        if let Some(epoch) = applied.lost {
            return Err(TxnError::Lost { txn, epoch });
        }
        if applied.gone {
            return Err(TxnError::Gone);
        }
        self.send_end(txn, end, origin).await
    }

    /// Sends the COMMIT / ROLLBACK that ends `txn`, once the session asked
    /// for it (a command above, or its automatic rollback).
    pub(crate) async fn send_end(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        let stmt = match end {
            session::TxnEnd::Commit => "COMMIT",
            session::TxnEnd::Rollback(_) => "ROLLBACK",
        };
        let mut sink = stream::Sink::collect(0);
        let r = self.exec(Stmt::from(stmt), &mut sink, origin, gate::Source::Internal, session::Purpose::End { txn, end }).await;
        match r.outcome {
            StreamOutcome::Unknown(_) if matches!(end, session::TxnEnd::Commit) => Err(TxnError::Failed(COMMIT_UNKNOWN.into())),
            StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err(TxnError::Failed(e)),
            _ if r.end_gone => Err(TxnError::Gone),
            _ => Ok(()),
        }
    }

    /// Runs `plan` (the one the Review dialog showed) in one transaction of
    /// this session, with binds. Refused while the session has a
    /// transaction of its own; each step must change exactly one row (a
    /// MySQL update 0 or 1); any failure rolls everything back. Waits for a
    /// run of the session to finish.
    pub async fn apply_edits(&self, plan: &sql::EditPlan) -> Result<AppliedEdits> {
        self.apply_edits_for(plan, None).await
    }

    /// [`UserSession::apply_edits`] from the tab tagged `tab` (see
    /// [`RunRequest::tab`]): every row it logs (the BEGIN, each step, the
    /// COMMIT or ROLLBACK) carries the tag.
    pub async fn apply_edits_for(&self, plan: &sql::EditPlan, tab: Option<u64>) -> Result<AppliedEdits> {
        let _lock = self.run_lock.lock().await;
        // In Activity, not in History: the user reviewed edits, not SQL.
        crate::RUN_TAB.scope(tab, UNRECORDED.scope((), self.apply_edits_in_transaction(plan))).await
    }

    /// The literal style of this session, for previews (MySQL: from
    /// `@@session.sql_mode`, read at connect).
    pub fn literal_style(&self) -> crate::engine::LiteralStyle {
        self.backend().literal_style()
    }

    async fn apply_edits_in_transaction(&self, plan: &sql::EditPlan) -> Result<AppliedEdits> {
        if plan.is_empty() {
            return Ok(AppliedEdits { statements: 0 });
        }
        if plan.engine != self.engine() {
            anyhow::bail!("These changes were reviewed for another engine, so they were not applied.");
        }
        let texts = plan.texts();
        let approved = match self.gated_run(gate::Source::Generated, &texts, RunRequest::default()).await {
            Ok(epoch) => epoch,
            Err(GateStop::Refused(r)) => return Err(r.into()),
            Err(GateStop::Confirm(c)) => {
                debug_assert!(false, "grid edits asked for a confirmation: {:?}", c.reasons);
                anyhow::bail!("These changes need a confirmation, so they were not applied.");
            }
        };
        // BEGIN, every edit and COMMIT on the session the gate approved: a
        // reconnect meanwhile refuses the rest rather than run it in
        // autocommit.
        APPROVED.scope(approved, self.send_edits(plan)).await?;
        Ok(AppliedEdits { statements: plan.steps.len() })
    }

    async fn send_edits(&self, plan: &sql::EditPlan) -> Result<()> {
        if self.in_transaction() {
            anyhow::bail!(
                "A transaction is open on this connection. Commit or roll it back first, so these changes run on their own."
            );
        }
        let caps = plan.engine.capabilities();
        if caps.begins_explicitly
            && let Outcome::Error(e) | Outcome::Unknown(e) = self.run_one("BEGIN", 0, Origin::User, gate::Source::Generated).await.outcome
        {
            anyhow::bail!(e);
        }
        for step in &plan.steps {
            let problem = match self.run_bound(&step.statement).await.outcome {
                Outcome::Error(e) | Outcome::Unknown(e) => Some(e),
                Outcome::Affected(n) => match step.verb {
                    "INSERT" => None,
                    "UPDATE" if n == 0 && caps.counts_changed_rows => None,
                    _ if n == 1 => None,
                    verb if n == 0 => Some(format!("{verb} matched no row: it was changed or deleted since it was fetched.")),
                    verb => Some(format!("{verb} matched {n} rows instead of one.")),
                },
                Outcome::Rows(_) => None,
            };
            if let Some(problem) = problem {
                self.roll_back_edits().await;
                anyhow::bail!(problem);
            }
        }
        if let Outcome::Error(e) | Outcome::Unknown(e) = self.run_one("COMMIT", 0, Origin::User, gate::Source::Generated).await.outcome {
            self.roll_back_edits().await;
            anyhow::bail!(e);
        }
        Ok(())
    }

    /// Runs one generated statement with its bound values (grid edits only).
    async fn run_bound(&self, stmt: &crate::bind::BoundStatement) -> StatementResult {
        let mut sink = stream::Sink::collect(0);
        let r = self.exec(Stmt::from(stmt), &mut sink, Origin::User, gate::Source::Generated, session::Purpose::Statement).await;
        let warnings = sink.warnings();
        let outcome = match r.outcome {
            StreamOutcome::Rows { .. } => Outcome::Rows(sink.into_result_set()),
            StreamOutcome::Affected(n) => Outcome::Affected(n),
            StreamOutcome::Error(e) => Outcome::Error(e),
            StreamOutcome::Unknown(e) => Outcome::Unknown(e),
        };
        StatementResult { sql: stmt.sql.clone(), outcome, elapsed: r.elapsed, error_kind: r.kind, note: r.note, kind: self.engine().dialect().statement_kind(&stmt.sql), warnings, sent: None }
    }

    async fn roll_back_edits(&self) {
        match self.snapshot().txn {
            Some(t) => {
                let _ = self.end_txn(t.id, session::TxnEnd::Rollback(RollbackCause::Failed), Origin::User).await;
            }
            None => {
                let _ = self.run_one("ROLLBACK", 0, Origin::User, gate::Source::Internal).await;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Closing
    // -----------------------------------------------------------------------

    /// Marks every unfinished run dropped and cancels it; queued runs never
    /// start.
    pub(crate) fn abandon_runs(&self) {
        self.closing.store(true, Ordering::SeqCst);
        let runs: Vec<Arc<RunShared>> = self.runs.lock().iter().filter_map(Weak::upgrade).collect();
        for r in runs {
            if !r.is_finished() {
                r.abandon();
            }
        }
    }

    /// Closes the session: cancels its runs and waits for them to drain
    /// (at most `drain`), rolls back an open transaction (Internal, cause
    /// SessionLost), logs off.
    pub(crate) async fn close(&self, drain: Duration, label: &str) {
        let started = Instant::now();
        self.abandon_runs();
        let lock = tokio::time::timeout(drain, self.run_lock.lock()).await.ok();
        if lock.is_some()
            && self.actor.usable()
            && let Some(t) = self.snapshot().txn
        {
            let _ = self.send_end(t.id, session::TxnEnd::Rollback(RollbackCause::SessionLost), Origin::Internal).await;
        }
        // Past the drain the sockets are closed under the run: the session
        // ends, so nothing can desync.
        let _ = tokio::time::timeout(Duration::from_secs(2), self.backend().close()).await;
        self.actor.stop_upkeep();
        self.actor.apply(session::Input::Close);
        self.tracer.record(Origin::Internal, label, started, Ok("closed".into()));
        drop(lock);
    }
}

/// A run's use of its connection: the pool settles it when the run ends,
/// however it ends.
struct InUse(Arc<UserSession>);

impl Drop for InUse {
    fn drop(&mut self) {
        self.0.pool_use_ended();
    }
}

/// The run's note when Jnana rolled back the transaction its own BEGIN
/// opened for a statement that failed.
pub const GUARD_ROLLED_BACK: &str = "Jnana's BEGIN for this statement was rolled back: it failed before writing anything.";

/// How long the link check after a failed statement may take: a link that
/// doesn't answer within it is lost.
const PING_AFTER_FAILURE: Duration = Duration::from_secs(5);

/// A statement whose cancel could not reach the server: the wait was
/// stopped and the session's connection closed. Its outcome is unknown.
pub(crate) fn cancel_unreached_message(name: &str) -> String {
    format!(
        "Stopped waiting: the cancel could not reach {name}, so the connection was closed. \
         The statement may or may not have run; check before you run it again."
    )
}

/// Whether the transaction open after a guarded statement failed is the one
/// Jnana's BEGIN opened for it (`same`, `Confirming`) and holds no write
/// (none counted, none the server reported uncounted): only then is it
/// rolled back at once. Never a user's or an agent's BEGIN.
fn guard_rollback_due(same: bool, opened_by: session::TxnOrigin, writes: usize, uncounted: bool) -> bool {
    same && opened_by == session::TxnOrigin::Confirming && writes == 0 && !uncounted
}

/// Oracle: a plain query (a top-level SELECT, or WITH … SELECT without
/// a PL/SQL function or procedure in its WITH clause), whose DBMS_OUTPUT a
/// query tab does not read right after it.
fn reads_no_output(stmt: &str) -> bool {
    let lead = crate::sql::leading_keywords(stmt, 2);
    let plsql_with = lead.first().is_some_and(|w| w == "WITH") && lead.get(1).is_some_and(|w| w == "FUNCTION" || w == "PROCEDURE");
    !plsql_with && crate::sql::first_keyword(stmt) == "SELECT"
}

/// A session's server id from the id it was opened with: a pid, a
/// connection id, or Oracle's `sid,serial` (the SID is what lock waits
/// name).
fn server_session_id_of(pid: &str) -> Option<i64> {
    pid.split(',').next()?.trim().parse().ok()
}

#[cfg(test)]
mod server_id_tests {
    use super::server_session_id_of;
    use crate::control::{BlockedBy, blocker_queries};
    use crate::Engine;

    #[test]
    fn server_ids_and_the_blockers_questions() {
        assert_eq!(server_session_id_of("4123"), Some(4123));
        assert_eq!(server_session_id_of("57,31207"), Some(57), "Oracle: the SID");
        assert_eq!(server_session_id_of(""), None);
        assert_eq!(server_session_id_of("x"), None);
        assert_eq!(blocker_queries(Engine::Postgres, 42), ["SELECT unnest(pg_blocking_pids(42))::text"]);
        let my = blocker_queries(Engine::MySql, 7);
        assert!(my[0].contains("performance_schema.data_lock_waits") && my[0].ends_with("WHERE r.PROCESSLIST_ID = 7"), "{}", my[0]);
        assert!(my[1].contains("information_schema.innodb_lock_waits") && my[1].ends_with("WHERE r.trx_mysql_thread_id = 7"), "{}", my[1]);
        assert_eq!(blocker_queries(Engine::Oracle, 57), ["SELECT TO_CHAR(blocking_session) FROM v$session WHERE sid = 57"]);
        assert_eq!(BlockedBy::from_rows(vec![Some("12".into()), None, Some("9".into()), Some("12".into())]), BlockedBy::Ids(vec![9, 12]));
        assert_eq!(BlockedBy::from_rows(vec![None]), BlockedBy::NotBlocked, "Oracle: NULL blocking_session");
        assert_eq!(BlockedBy::from_rows(Vec::new()), BlockedBy::NotBlocked);
    }
}

#[cfg(test)]
mod guard_tests {
    use super::guard_rollback_due;
    use crate::session::TxnOrigin;

    #[test]
    fn only_jnanas_own_empty_guard_transaction_is_rolled_back() {
        assert!(guard_rollback_due(true, TxnOrigin::Confirming, 0, false));
        assert!(!guard_rollback_due(false, TxnOrigin::Confirming, 0, false), "another transaction");
        assert!(!guard_rollback_due(true, TxnOrigin::User, 0, false), "the user's or an agent's BEGIN");
        assert!(!guard_rollback_due(true, TxnOrigin::Implicit, 0, false));
        assert!(!guard_rollback_due(true, TxnOrigin::Confirming, 1, false), "a write ran");
        assert!(!guard_rollback_due(true, TxnOrigin::Confirming, 0, true), "the server holds uncounted writes");
    }
}

#[cfg(test)]
mod output_tests {
    use super::reads_no_output;

    #[test]
    fn plain_queries_skip_the_dbms_output_read() {
        assert!(reads_no_output("select * from dual"));
        assert!(reads_no_output("/* lead */ SELECT 1 FROM dual"));
        assert!(reads_no_output("WITH x AS (SELECT 1 a FROM dual) SELECT * FROM x"));
        assert!(!reads_no_output("BEGIN DBMS_OUTPUT.PUT_LINE('x'); END;"));
        assert!(!reads_no_output("DECLARE n NUMBER; BEGIN n := 1; END;"));
        assert!(!reads_no_output("CALL p()"));
        assert!(!reads_no_output("UPDATE t SET v = 1"));
        assert!(!reads_no_output("WITH x AS (SELECT 1 FROM dual) DELETE FROM t"));
        assert!(!reads_no_output("WITH FUNCTION f RETURN NUMBER IS BEGIN DBMS_OUTPUT.PUT_LINE('f'); RETURN 1; END; SELECT f FROM dual"));
    }
}
