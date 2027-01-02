//! One user session of a connection: a server session with its own Session
//! actor (link, transaction, epoch, tokens, upkeep), backend and run lock.
//! Everything that depends on one server session lives here; the
//! connection (`crate::Connection`) holds 1..=limit of them.
//!
//! This file holds [`UserSession`] itself (its state, construction, facts and
//! close) and the statement pipeline every run goes through (`exec`, `send`,
//! the `run_*` and `*_as` entries); what else a session does lives in
//! children, each an `impl UserSession`:
//! - `starts`: the owned-run machinery and every `start_*` entry.
//! - `gating`: the mode, the agent's tag and access, and `gated_run`.
//! - `link`: cancel, ping and reconnect.
//! - `state`: autocommit, warnings, notices, NLS, schema and the one-off
//!   reads on the backend.
//! - `transactions`: commit, rollback, grid edits and replayed settings.
//! - `edit_txn`: the grid's edit transaction, one action at a time.
//! - `stop`: Stop for what is sent outside an owned run (COMMIT, ROLLBACK,
//!   grid edits).
//! - `outstanding`: Jnana's own statements with an end, and the one still
//!   unanswered.
//! - `program`: what a MySQL or MariaDB `CALL` or compound statement changed.
//! - `shared`: what goes around an agent's statement in a transaction that
//!   isn't all its own.
//! - `repeated_hour`: MySQL's TIMESTAMP keys that name two moments.
//!
//! Not here: the session actor and its state machine (`session.rs`), the
//! connection's pool and lanes (`connection.rs`, `pool.rs`), the gate's rules
//! (`gate.rs`).

mod edit_txn;
mod gating;
mod link;
mod outstanding;
mod program;
mod repeated_hour;
mod shared;
mod starts;
mod state;
mod stop;
mod transactions;

use outstanding::Waited;

pub use edit_txn::{EditBy, EditFailure, EditFailureKind};
pub use link::SilentSession;
pub use shared::{AgentEnded, EndedHow};
pub use state::SchemaOwed;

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
    APPROVED, AppliedEdits, ConnectError, Engine, ErrorKind, Exec, Executed, GateStop, Origin, Outcome,
    ReconnectMode, SESSION_LOST, ServerInfo, SessionBackend, SessionId, SessionSchema, Shared, Stage, StageState,
    RUN_NAMES, RUN_SOURCE, RUN_STATEMENT, StatementClass, StatementResult, Tracer, UNLISTED, UNRECORDED, gate, in_flight_of, limits, safety, sql,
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
    /// The SSH tunnel the backend goes through, if it goes through one.
    way: parking_lot::RwLock<Option<crate::ssh::TunnelWay>>,
    /// Held for a whole run, and by commit, rollback, grid edits, schema
    /// switches, replays and the automatic ROLLBACK: nothing slips between a
    /// run's statements.
    pub(crate) run_lock: tokio::sync::Mutex<()>,
    /// The grid's edit transaction, if it opened one.
    edits: parking_lot::Mutex<edit_txn::EditState>,
    info: parking_lot::RwLock<ServerInfo>,
    session_schema: parking_lot::RwLock<SessionSchema>,
    /// What the control lane cancels for this session.
    address: parking_lot::RwLock<Target>,
    tracer: Tracer,
    /// Its server id for its Activity lines (changes on reconnect).
    pid: crate::PidCell,
    /// Runs started on the session (for close).
    runs: Mutex<Vec<Weak<RunShared>>>,
    /// The COMMIT, ROLLBACK or edit under way, for Stop (see `stop`).
    stoppable: Mutex<Option<Arc<RunShared>>>,
    /// A statement of Jnana's own still unanswered (see `outstanding`).
    unanswered: Arc<Mutex<Option<outstanding::Outstanding>>>,
    /// The safety check got no answer: run before the next statement.
    recheck_due: AtomicBool,
    /// Closing: queued runs never start.
    closing: AtomicBool,
    /// The statement-timeout watchdog said once that it cannot cancel.
    timeout_warned: AtomicBool,
    /// The run left running past its time limit, and what to say of it (see
    /// [`UserSession::past_limit`]).
    past_limit: Mutex<Option<(session::RunId, Arc<str>, bool)>>,
    /// A transaction was open before the statement last sent.
    open_before: AtomicBool,
    /// A COMMIT waits, unsent, for a server that isn't answering.
    commit_unsent: AtomicBool,
    /// Why the last statement that lost the session lost it.
    last_end: Mutex<Option<(Epoch, session::SessionEnd)>>,
    /// The statement whose answer is in: no cancel of it is sent from then.
    answered_run: Mutex<Option<session::RunId>>,
    /// Read while a cancel is on its way; written (and let go) once a
    /// statement has answered, so that none is still travelling when Jnana
    /// sends the next thing.
    cancels: tokio::sync::RwLock<()>,
    /// While a plan's statement is watched on MySQL (`Some`): whether it was
    /// waiting for a lock right before its cancel went.
    pub(crate) lock_at_cancel: Mutex<Option<Option<bool>>>,
    /// The transaction to ask the server about before anything else is sent
    /// (MySQL, Oracle), what to tell if it was committed, and Oracle's id
    /// of it.
    to_settle: Mutex<Option<(TxnId, Option<String>, Option<String>)>>,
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
    /// MySQL: what the server listed (level, code, message) for the last
    /// statement of the user's, when Jnana's own ROLLBACK after it emptied
    /// that list. Told with a diagnostics statement typed next.
    cleared_diagnostics: parking_lot::Mutex<Vec<(String, String, String)>>,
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
    /// What the user is owed about the last COMMIT that went through
    /// ([`UserSession::take_commit_note`]).
    commit_note: parking_lot::Mutex<Option<String>>,
    /// The statement last sent is one that can change data.
    writing: AtomicBool,
    /// The statement running now, whether a change was open before it and
    /// when it went: read only where a Stop asks.
    last_sent: parking_lot::Mutex<(Arc<str>, bool, Instant)>,
    /// The run whose cancel is being sent again.
    resending: parking_lot::Mutex<Option<session::RunId>>,
    /// Of which run the server last took a cancel, when first and when last.
    cancel_taken: parking_lot::Mutex<Option<(session::RunId, Instant, Instant)>>,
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
    /// An agent's statement that ended a transaction with something of the
    /// person's in it, until the terminal takes it.
    agent_ended: parking_lot::Mutex<Option<AgentEnded>>,
}

/// The error of a COMMIT in a failed PostgreSQL transaction, which the
/// server answers with ROLLBACK.
pub const COMMIT_ROLLED_BACK: &str =
    "Nothing was committed: an earlier statement failed in this transaction, so the server rolled it back.";

/// The error of a COMMIT PostgreSQL answered with ROLLBACK when Jnana didn't
/// know the transaction had failed.
pub const COMMIT_ANSWERED_ROLLBACK: &str =
    "Nothing was committed: the transaction had failed on the server, which rolled it back instead. Run the changes again.";

/// Said of a statement after which the server says its transaction has
/// failed.
const FAILED_SINCE: &str = "The server says this transaction has failed: nothing in it can be committed. Roll it back.";

/// A statement held back because the safety check after an earlier one is
/// still unanswered.
const SAFETY_UNVERIFIED: &str =
    "Not run: the server hasn’t answered Jnana’s check of this connection’s safety settings. Run it again in a moment, or reconnect.";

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
                    | session::SessionEvent::TxnEndedUnseen(_)
                    | session::SessionEvent::TxnPrepared(_)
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
            way: Default::default(),
            run_lock: tokio::sync::Mutex::new(()),
            edits: Default::default(),
            info: parking_lot::RwLock::new(info),
            session_schema: Default::default(),
            address: parking_lot::RwLock::new(address),
            tracer,
            pid,
            runs: Mutex::new(Vec::new()),
            stoppable: Mutex::new(None),
            unanswered: Arc::default(),
            recheck_due: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            timeout_warned: AtomicBool::new(false),
            past_limit: Mutex::new(None),
            open_before: AtomicBool::new(false),
            commit_unsent: AtomicBool::new(false),
            last_end: Mutex::new(None),
            answered_run: Mutex::new(None),
            cancels: Default::default(),
            lock_at_cancel: Default::default(),
            to_settle: Mutex::new(None),
            txn_check_off: AtomicBool::new(false),
            terminal_nls: parking_lot::Mutex::new(Vec::new()),
            last_warnings: std::sync::atomic::AtomicU32::new(0),
            warning_rows: parking_lot::Mutex::new(Vec::new()),
            cleared_diagnostics: parking_lot::Mutex::new(Vec::new()),
            more_results: parking_lot::Mutex::new(Vec::new()),
            last_notices: parking_lot::Mutex::new(Vec::new()),
            autocommit_on: parking_lot::Mutex::new(None),
            commit_note: parking_lot::Mutex::new(None),
            writing: AtomicBool::new(false),
            last_sent: parking_lot::Mutex::new(("".into(), false, Instant::now())),
            resending: Default::default(),
            cancel_taken: Default::default(),
            confirm_applied: AtomicBool::new(shared_confirm_off),
            manual_commit: AtomicBool::new(false),
            output_enabled: AtomicBool::new(false),
            output_off_by_user: AtomicBool::new(false),
            runner: parking_lot::Mutex::new(if agent.is_some() { crate::Runner::Agent } else { crate::Runner::User }),
            server_read_only: AtomicBool::new(false),
            agent_ended: parking_lot::Mutex::new(None),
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

    /// Whether a COMMIT of the open transaction (or a statement that commits
    /// it) is on its way to the server: it can't be taken back.
    pub fn is_committing(&self) -> bool {
        self.actor.is_committing()
    }

    /// Ends the connection of a COMMIT nobody can vouch for, rolling back
    /// first (Oracle commits on a clean logoff), and opens a new one where
    /// the connection reconnects by itself. Returns what to say of it.
    async fn close_after_unknown(&self, epoch: Epoch) -> &'static str {
        let backend = self.backend();
        let _ = tokio::time::timeout(limits::CLOSE_ROLLBACK.get(), async {
            let mut sink = stream::Sink::collect(0);
            let _ = backend.execute_own("ROLLBACK", &mut sink).await;
        })
        .await;
        let old = backend.clone();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(2), old.close()).await;
        });
        self.actor.apply(session::Input::Ending { end: session::SessionEnd::UnknownCommit, epoch });
        let applied = self.actor.apply(session::Input::LinkLost { in_flight: None, epoch });
        if applied.actions.contains(&session::Action::Reconnect) {
            let _ = Box::pin(self.replace_session(|_, _| {}, true)).await;
            CLOSED_AFTER_UNKNOWN
        } else {
            CLOSED_AFTER_UNKNOWN_MANUAL
        }
    }

    /// What closing the connection now would cost, for what a Stop that
    /// can't reach the server says.
    pub(crate) fn closing_costs(&self) -> control::Closing {
        // A statement that commits by itself also "is committing" where a
        // transaction is open, though nobody typed a COMMIT.
        if self.commits_itself() {
            if self.is_committing() { control::Closing::RunsOnSaving } else { control::Closing::RunsOn }
        } else if self.is_committing() {
            control::Closing::Commit
        } else if self.snapshot().txn.is_some() || self.writing.load(Ordering::Relaxed) {
            control::Closing::Undoes
        } else {
            control::Closing::Nothing
        }
    }

    /// What to say of the statement running now when its time limit has
    /// passed and it still runs: shown where the run's state is, with a Stop
    /// beside it.
    pub fn past_limit(&self) -> Option<Arc<str>> {
        let said = self.past_limit.lock();
        said.as_ref().filter(|(run, ..)| self.actor.is_running(*run)).map(|(_, words, _)| words.clone())
    }

    /// The first words for `run` stand: what is shown doesn't change under
    /// the reader, except that being left running is said over a retry.
    fn hold_past_limit(&self, run: session::RunId, limit: Duration, how: PastLimit<'_>) {
        let kept = matches!(how, PastLimit::Kept);
        let mut said = self.past_limit.lock();
        if !self.actor.is_running(run) || said.as_ref().is_some_and(|(held, _, was_kept)| *held == run && (*was_kept || !kept)) {
            return;
        }
        let words = how.words(limit, self.commits_itself(), self.is_committing());
        self.tracer.record(Origin::Internal, "-- statement time limit passed: still running", Instant::now(), Err(words.clone()));
        *said = Some((run, words.into(), kept));
    }

    /// Whether a change was open before the statement running now: closing
    /// its connection would undo more than the statement's own work.
    pub(crate) fn change_was_open(&self) -> bool {
        self.open_before.load(Ordering::Relaxed)
    }

    /// What is said where only closing the connection would stop the
    /// statement and that is not Jnana's or an agent's to do.
    pub(crate) fn only_closing_stops(&self) -> String {
        only_closing_stops(self.commits_itself(), self.is_committing())
    }

    /// Whether the statement last sent commits as it runs, so that the
    /// server may go on with it: not MariaDB's statements that commit
    /// nothing, nor what PostgreSQL runs inside the open transaction. Worked
    /// out when asked, never on a statement's own way.
    fn commits_itself(&self) -> bool {
        let (stmt, in_txn, _) = self.last_sent.lock().clone();
        let engine = self.engine();
        crate::commits_implicitly(&stmt, engine)
            && !(engine == Engine::MySql && crate::commits_nothing_on(&stmt, &self.server_info().version))
            && !(engine == Engine::Postgres && in_txn)
    }

    /// Live tests: leaves what a Stop that lands as a statement ends leaves
    /// behind (Oracle's flag, set after the statement cleared it).
    #[cfg(any(test, feature = "test-support"))]
    pub fn leave_a_late_stop_for_test(&self) {
        if let SessionBackend::Oracle(o) = &*self.backend() {
            o.stop_fetching();
        }
    }

    /// Live tests: sends `sql` on this session's server connection past
    /// Jnana, which hears nothing of it.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn run_behind_jnana_for_test(&self, sql: &str) {
        let mut sink = stream::Sink::collect(0);
        let _ = self.backend().execute(sql, &[], &mut sink, None).await;
    }

    /// Why the server session of `epoch` was lost, when a statement found it
    /// so: still known after a reconnect has replaced it, and never said of
    /// another epoch's.
    fn last_end(&self, epoch: Epoch) -> Option<session::SessionEnd> {
        self.last_end.lock().as_ref().filter(|(e, _)| *e == epoch).map(|(_, end)| end.clone())
    }

    /// Whether an agent's own statement on this session opened the open
    /// transaction. Any other (the person's, one found open, Jnana's) is not
    /// an agent's.
    pub fn agent_opened_txn(&self) -> bool {
        self.snapshot().txn.is_some_and(|t| {
            let held = t.held();
            held.opened_by.as_ref().is_some_and(|by| *by != session::Party::You && !held.released(by))
        })
    }

    /// Whether the open transaction holds something of the person's that can
    /// be lost (a change, a lock, a setting): no agent may roll it back, by
    /// closing the terminal or otherwise.
    pub fn persons_change_open(&self) -> bool {
        self.snapshot().txn.is_some_and(|t| session::persons_stake(&t.writes))
    }

    /// What the doors say of `stmt`, run for `who`, as things stand: the
    /// person's word, asked for the first time or again, is needed, or not
    /// (#282). `exec` judges each statement again as it is sent.
    pub fn judge(&self, stmt: &str, who: &gate::Who) -> session::Verdict {
        // Terminals only: a file's or a table tab's transaction is refused as
        // a whole, before this.
        let Some(txn) = self.snapshot().txn.filter(|_| self.id.is_terminal()) else { return session::Verdict::Runs(None) };
        let Some(session::Party::Agent(agent)) = self.party_of(who.clone()) else { return session::Verdict::Runs(None) };
        let shared = self.shared_with_others(&agent);
        let by = session::Party::Agent(agent);
        let engine = self.engine();
        let word = match who {
            gate::Who::Agent(Some(note)) => note.word.clone(),
            _ => None,
        };
        session::judge(
            &txn,
            session::Judged {
                stmt,
                engine,
                step: session::TxnStep::with(stmt, engine, false),
                by,
                shared,
                rolls_back_yours: self.actor.rolls_back_yours(stmt),
                own_id: self.server_session_id(),
                word,
            },
        )
    }

    /// Release: the agents let go of what they have in the open transaction,
    /// which is the person's to end from now on. Who wrote it stays said.
    pub fn release_to_user(&self) {
        self.actor.apply(session::Input::Released);
    }

    /// Whose the statements of the current run are, by its request alone;
    /// `None`: Jnana's own.
    fn run_party(&self) -> Option<session::Party> {
        self.party_of(crate::current_run_who())
    }

    fn party_of(&self, who: gate::Who) -> Option<session::Party> {
        match who {
            gate::Who::You => Some(session::Party::You),
            gate::Who::Agent(note) => {
                // With no note, the session's own tag names it.
                let note = note.or_else(|| self.history_agent());
                let key = note.as_ref().map(|n| n.session.clone().unwrap_or_else(|| n.name.clone()));
                let name = note.map(|n| n.agent_name.unwrap_or(n.name));
                let unnamed = || Arc::from("The agent");
                Some(session::Party::Agent(session::AgentParty { key: key.unwrap_or_else(unnamed), name: name.unwrap_or_else(unnamed) }))
            }
            gate::Who::Jnana(_) => None,
        }
    }

    /// Whether a Stop on this session only says why it can't cancel, the
    /// first time: the second closes the connection.
    pub fn stop_only_informs(&self) -> bool {
        self.cancel_unavailable().is_some()
    }

    /// What a COMMIT that went through left to say (PostgreSQL: not yet on
    /// the standby); once.
    pub fn take_commit_note(&self) -> Option<String> {
        self.commit_note.lock().take()
    }

    /// What became of the open transaction after its COMMIT failed with
    /// `error` on a link that answers: by the error itself, else as the
    /// server says where it can, else unknown. Never "still open" unsure.
    async fn commit_verdict(&self, error: &str) -> CommitVerdict {
        let engine = self.engine();
        if sql::server_rolled_back(engine, error) || sql::failed_commit_rolled_back(engine, error) {
            return CommitVerdict::RolledBack;
        }
        // XAER_RMFAIL: an XA transaction refuses a plain COMMIT and stays.
        // Not so a COMMIT that a read-only server refuses (1290): the server
        // rolls back first.
        if engine == Engine::MySql && error.starts_with("ERROR 1399 ") {
            return CommitVerdict::StillOpen;
        }
        // MySQL, MariaDB: an interrupted COMMIT may have been saved, and
        // "no transaction" (or a chained one) says nothing either way.
        if engine == Engine::MySql && stopped_statement(error) {
            return CommitVerdict::Unknown;
        }
        match self.server_txn().await {
            Some(session::ServerTxn::Open { .. } | session::ServerTxn::Aborted) => CommitVerdict::StillOpen,
            // Oracle: none open says nothing of whether it committed first.
            Some(session::ServerTxn::None) if engine != Engine::Oracle => CommitVerdict::RolledBack,
            _ => CommitVerdict::Unknown,
        }
    }

    /// A statement that commits by itself, and the server couldn't be asked
    /// afterwards. Once it answers, it is asked whether the transaction is
    /// still open (`before`: Oracle's id of it); where it isn't, it was
    /// committed, and `said` tells it (`None`: the statement's error doesn't
    /// let it be told, so it ends unknown). Until then a lost session leaves
    /// it unknown, never rolled back.
    fn ask_once_answered(&self, stmt: &str, said: Option<String>, before: Option<String>) {
        let (Some(me), Some(txn)) = (self.shared.session(self.id), self.snapshot().txn.map(|t| t.id)) else { return };
        self.actor.apply(session::Input::InDoubt { statement: Some(stmt.trim().to_string()) });
        *self.to_settle.lock() = Some((txn, said, before));
        crate::runtime().spawn(async move {
            if me.answered().await != Waited::Ready {
                return;
            }
            let _lock = me.run_lock.lock().await;
            me.settle_committed().await;
        });
    }

    /// The question [`Self::ask_once_answered`] left, asked before anything
    /// else is sent on the session: a statement sent first would open a new
    /// transaction, and the server's "open" would then keep the committed
    /// writes listed. The caller holds the run lock.
    pub(super) async fn settle_committed(&self) {
        let Some((txn, said, before)) = self.to_settle.lock().clone() else { return };
        let still = self.snapshot().txn.is_some_and(|t| t.id == txn);
        let open = match before {
            _ if !still => Some(true),
            Some(before) => self.local_txn_id().await.map(|now| now.as_ref() == Some(&before)),
            None => self.server_flag(true).await,
        };
        // No answer yet: asked again next time.
        let Some(open) = open else { return };
        *self.to_settle.lock() = None;
        if open {
            self.actor.apply(session::Input::InDoubt { statement: None });
        } else if self.snapshot().txn.is_some_and(|t| t.id == txn) {
            let (input, said) = match said {
                Some(said) => (session::Input::CommittedBefore, said),
                None => (session::Input::EndedUnseen, NONE_OPEN_UNSURE.to_string()),
            };
            self.actor.apply(input);
            self.tracer.record(Origin::Internal, "-- asked again once the server answered", Instant::now(), Ok(said));
        }
    }

    /// Before the person's COMMIT or ROLLBACK (`commit`), while
    /// [`Self::ask_once_answered`]'s question is open. The server is asked
    /// again (a late break is spent on the first asking). Still not known,
    /// what they asked for is what is sent, on this connection: a COMMIT saves
    /// what is still open, so where the statement itself could only have
    /// committed, "committed" is true and the normal path tells it (`Ok`).
    /// Otherwise it is sent here and the earlier changes end unknown (`Err`,
    /// with what became of the statement). The caller holds the run lock.
    pub(super) async fn settle_before_end(&self, commit: bool) -> Result<(), UnsettledEnd> {
        for _ in 0..3 {
            self.settle_committed().await;
            if self.to_settle.lock().is_none() {
                return Ok(());
            }
            tokio::time::sleep(SETTLE_AGAIN).await;
        }
        // Nothing is sent behind a question the server hasn't answered.
        if self.read_unanswered() {
            return Err(UnsettledEnd::NotSent("Nothing was sent: whether your earlier changes were committed isn't known until the server answers.".into()));
        }
        let Some((txn, said, _)) = self.to_settle.lock().clone() else { return Ok(()) };
        if self.snapshot().txn.is_none_or(|t| t.id != txn) || (commit && said.is_some()) {
            *self.to_settle.lock() = None;
            self.actor.apply(session::Input::InDoubt { statement: None });
            return Ok(());
        }
        let stmt = if commit { "COMMIT" } else { "ROLLBACK" };
        // Once it may have gone, a later answer proves no commit: it is
        // never told as saved.
        if let Some(open) = self.to_settle.lock().as_mut() {
            open.1 = None;
        }
        let started = Instant::now();
        match self.own_exec(stmt, 0).await {
            Some((Ok(Exec::Error(e)), _)) => {
                self.tracer.record(Origin::User, stmt, started, Err(e.clone()));
                Err(UnsettledEnd::NotSent(format!("The server refused the {stmt}: {e} Whether your earlier changes were committed isn't known yet.")))
            }
            Some((Ok(_), _)) => {
                *self.to_settle.lock() = None;
                self.tracer.record(Origin::User, stmt, started, Ok("sent".into()));
                self.actor.apply(session::Input::EndedUnseen);
                Err(UnsettledEnd::Taken(format!("The {stmt} was sent. Whether your earlier changes were committed before it is unknown: check what was saved.")))
            }
            // Unanswered or cut: the session's own handling tells the rest.
            _ => Err(UnsettledEnd::Unanswered(format!("The {stmt} was sent and not answered: whether your earlier changes were committed is unknown."))),
        }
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

    /// MySQL, MariaDB: the server's last packet said a transaction is open
    /// and Jnana tracks none. It is tracked from here, as the person's (no
    /// agent may end it); whether it was.
    async fn adopt_unseen_txn(&self) -> bool {
        if self.engine() != Engine::MySql || self.in_transaction() || self.server_flag(false).await != Some(true) {
            return false;
        }
        // Found open: the person's, with what may be a write in it.
        self.actor.apply(session::Input::RunBy { by: Some(session::Party::You), marks: false, wrote: true, unsure: false, setting: false });
        self.actor.apply(session::Input::BeginImplicit);
        self.snapshot().txn.is_some()
    }

    /// Time left before the open transaction rolls back by itself.
    pub fn auto_rollback_in(&self) -> Option<Duration> {
        self.snapshot().txn?.remaining(self.actor.now())
    }

    // -----------------------------------------------------------------------
    // The gate and execution
    // -----------------------------------------------------------------------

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
        // History: a user statement (not one Jnana generated) is recorded:
        // the run, never its result's rows.
        let recorded = origin == Origin::User && UNRECORDED.try_with(|_| ()).is_err();
        // An end (`Purpose::End`) that found its transaction already ended.
        let mut end_gone = false;
        let mut note = None;
        // What became of the statement when the link dropped under it, and
        // who stopped it (Activity's row; the drift note is added below).
        let mut said = crate::Said::default();
        let mut sent = false;
        // Held from just before the statement goes out, for a quit while it
        // is at the server.
        let mut history_run = None;
        let closing_guard = closes_guard(purpose, stmt);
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
        // A safety check given up on earlier: before anything of the user's.
        let unverified = origin == Origin::User
            && purpose == session::Purpose::Statement
            && self.recheck_due.load(Ordering::Relaxed)
            && !self.verify_safety().await;
        // So this statement is told as not run, never "may or may not".
        self.notice_cut();
        // A transaction the server holds and Jnana didn't know of, found
        // before this statement: this one didn't open it, so it is the
        // person's. Found so, nothing of Jnana's own (START TRANSACTION,
        // ROLLBACK) is sent into it either.
        let found = source != gate::Source::Internal && purpose == session::Purpose::Statement && self.adopt_unseen_txn().await;
        // The door an agent's statement goes through by the person's word.
        let mut door = None;
        let refusal = if source == gate::Source::Internal {
            None
        } else if found && self.history_agent().is_some() {
            Some(FOUND_OPEN.to_string())
        } else if matches!(self.run_party(), Some(session::Party::Agent(_))) && self.actor.takes_persons_savepoint(stmt) {
            Some(PERSONS_SAVEPOINT.to_string())
        } else {
            gate::refusal_for(self.mode(), engine, source, self.in_transaction(), stmt, &name).map(|r| r.message).or_else(|| {
                if purpose != session::Purpose::Statement || origin != Origin::User {
                    return None;
                }
                match self.judge(stmt, &crate::current_run_who()) {
                    session::Verdict::Runs(through) => {
                        door = through;
                        // A card's word is good once.
                        if through.is_some()
                            && let gate::Who::Agent(Some(note)) = crate::current_run_who()
                            && let Some(session::Word::Once(seen)) = note.word
                        {
                            self.actor.apply(session::Input::Spend { card: seen.card() });
                        }
                        None
                    }
                    session::Verdict::NeedsWord(_) => Some(NEEDS_WORD.to_string()),
                    session::Verdict::NotSent => Some(ALREADY_OPEN.to_string()),
                }
            })
        };
        let (outcome, kind) = if let Some(message) = refusal {
            (StreamOutcome::Error(message), Some(ErrorKind::Refused))
        } else if !self.actor.usable() {
            if self.profile().reconnect == ReconnectMode::Manual {
                (StreamOutcome::Error(gate::session_lost_message(&name)), Some(ErrorKind::SessionLost))
            } else {
                // Lost earlier (keep-alive or a failed statement): reconnect
                // once now, but never run the statement on the new session.
                let msg = self.recover().await;
                (StreamOutcome::Error(msg), Some(ErrorKind::SessionLost))
            }
        } else if unverified {
            (StreamOutcome::Error(SAFETY_UNVERIFIED.into()), Some(ErrorKind::Refused))
        } else {
            let in_txn = self.in_transaction();
            let guard = if source == gate::Source::Internal {
                gate::Guard::None
            } else {
                gate::guard(self.mode(), engine, stmt, gate::guard_class(stmt, class), in_txn)
            };
            let (before, after) = gate::guard_statements(guard, engine);
            // The COMMIT is safe only where READ ONLY is held to: elsewhere
            // it could save a write, so ROLLBACK ends it.
            let after = match after {
                Some("COMMIT") if !crate::engine::mysql::dialect::keeps_read_only(&self.server_info().version) => Some("ROLLBACK"),
                other => other,
            };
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
                Ok(()) if !closing_guard && !Self::run_may_send() => {
                    // Jnana's own BEGIN, for a write that never went.
                    if guard == gate::Guard::Begin
                        && self.actor.usable()
                        && let Some(t) = self.snapshot().txn
                        && guard_rollback_due(true, t.opened_by, t.writes.len(), t.writes.uncounted())
                    {
                        let _ = Box::pin(self.send_end(t.id, session::TxnEnd::Rollback(RollbackCause::Failed), Origin::Internal)).await;
                    }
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
                    // A failed read aborts a PostgreSQL transaction: one in
                    // the grid's edit transaction runs behind a savepoint,
                    // so it never costs the edits (docs/PHASE32.md).
                    let guarded_read = engine == Engine::Postgres
                        && class == StatementClass::Read
                        && purpose == session::Purpose::Statement
                        && source != gate::Source::Internal
                        && self.in_edit_txn();
                    if guarded_read {
                        let mut s = stream::Sink::collect(0);
                        let set = Box::pin(self.exec(Stmt::from(SET_READ_POINT), &mut s, Origin::Internal, gate::Source::Internal, session::Purpose::Statement));
                        let _ = UNLISTED.scope((), set).await;
                    }
                    if recorded {
                        history_run = self.shared.history_sent(input.typed.unwrap_or(stmt), class, self.history_agent());
                    }
                    said.in_read_guard = guard == gate::Guard::ReadTxn;
                    // An agent's statement going into a transaction that
                    // isn't all its own (#282).
                    // Not in the grid's edit transaction: a failure there
                    // takes back all of the edit.
                    let in_shared = match self.run_party() {
                        Some(session::Party::Agent(agent))
                            if source != gate::Source::Internal
                                && purpose == session::Purpose::Statement
                                && origin == Origin::User
                                && !self.in_edit_txn()
                                && self.shared_with_others(&agent) =>
                        {
                            Some(agent)
                        }
                        _ => None,
                    };
                    // What of the person's is there to be lost, where the
                    // server can take it all back: an agent's statement in a
                    // shared transaction, and on MySQL the person's own.
                    let persons = (engine != Engine::Postgres
                        && source != gate::Source::Internal
                        && purpose == session::Purpose::Statement
                        && origin == Origin::User
                        && (in_shared.is_some() || engine == Engine::MySql && self.run_party() == Some(session::Party::You)))
                    .then(|| self.persons_part())
                    .flatten();
                    let shield = match &in_shared {
                        Some(_) => self.set_shield().await,
                        None => None,
                    };
                    // A COMMIT over the person's changes that a deferred rule
                    // would refuse takes them with it: the rules are checked
                    // first, inside the transaction.
                    let unmet = match door {
                        Some(session::Door::Saves)
                            if engine != Engine::MySql
                                && sql::leading_keywords(stmt, 1).first().is_some_and(|w| w == "COMMIT" || w == "END")
                                && !matches!(shield, Some(Err(_))) =>
                        {
                            self.check_deferred().await.err()
                        }
                        _ => None,
                    };
                    let replaceable = source != gate::Source::Internal
                        && purpose == session::Purpose::Statement
                        && engine != Engine::Postgres
                        && session::cant_tell(stmt, engine);
                    let call_mark = match replaceable {
                        true => self.mark_txn().await,
                        false => None,
                    };
                    let mut not_sent = false;
                    let (mut outcome, kind) = match (&shield, unmet) {
                        // No way back could be set: not sent.
                        (Some(Err((e, kind))), _) => {
                            not_sent = true;
                            (StreamOutcome::Error(e.clone()), *kind)
                        }
                        (_, Some((e, kind))) => {
                            not_sent = true;
                            (StreamOutcome::Error(e), kind)
                        }
                        _ => self.send(input, sink, class, origin, purpose, &mut end_gone, &mut said).await,
                    };
                    if let Some(Ok(point)) = &shield {
                        // Stopped before it went: nothing of it to speak of.
                        let went = !not_sent && kind != Some(ErrorKind::Refused) && !sink.not_sent();
                        self.leave_shield(point, stmt, went, &mut outcome).await;
                    }
                    if let Some(mark) = call_mark {
                        self.see_replaced(mark, &mut outcome, sink).await;
                    }
                    if let Some(before) = &persons {
                        let agent = in_shared.as_ref().map(|a| a.name.as_ref());
                        if said.rolled_back_all {
                            self.say_all_lost(before, agent, stmt, &mut outcome);
                        }
                        if let Some(agent) = agent {
                            self.note_agent_ended(before, agent, stmt, door, said.rolled_back_all);
                        }
                    }
                    if in_shared.is_some()
                        && engine == Engine::MySql
                        && self.snapshot().txn.is_some()
                        && safety::runs_a_program(stmt, engine)
                        && let StreamOutcome::Error(e) = &mut outcome
                    {
                        e.push('\n');
                        e.push_str(shared::CALL_MAY_HAVE_LEFT);
                    }
                    if guarded_read && self.actor.usable() {
                        let end = if matches!(outcome, StreamOutcome::Error(_)) { UNDO_READ } else { KEEP_READ };
                        let mut s = stream::Sink::collect(0);
                        let ended = Box::pin(self.exec(Stmt::from(end), &mut s, Origin::Internal, gate::Source::Internal, session::Purpose::Statement));
                        let _ = UNLISTED.scope((), ended).await;
                    }
                    // A read Jnana wrapped that tried to write: say how to
                    // run it.
                    // Not where the connection is read-only: BEGIN changes
                    // nothing there.
                    if guard == gate::Guard::ReadTxn
                        && !self.mode().read_only
                        && let StreamOutcome::Error(e) = &mut outcome
                    {
                        gate::explain_read_only_refusal(e);
                    }
                    // `send` refuses (sends nothing) on a replaced session.
                    sent = kind != Some(ErrorKind::Refused) && !sink.not_sent();
                    // A statement the server couldn't parse opened no table
                    // and no transaction: the ROLLBACK after a read alone
                    // would end nothing, and only empty the server's list.
                    let nothing_opened = guard == gate::Guard::EndRead && unparsed(engine, &outcome);
                    let asks_diagnostics = gate::reads_diagnostics(stmt, engine);
                    if origin == Origin::User && engine == Engine::MySql {
                        let mut cleared = self.cleared_diagnostics.lock();
                        if !asks_diagnostics {
                            cleared.clear();
                        } else if !cleared.is_empty() {
                            note = Some(cleared_words(&cleared));
                        }
                    }
                    if let Some(a) = after
                        && !nothing_opened
                        && self.actor.usable()
                    {
                        if origin == Origin::User && engine == Engine::MySql {
                            self.keep_diagnostics(&outcome, sink.warnings()).await;
                        }
                        let mut s = stream::Sink::collect(0);
                        let _ = Box::pin(self.exec(Stmt::from(a), &mut s, Origin::Internal, gate::Source::Internal, session::Purpose::Guard)).await;
                    }
                    // The statement failed (the server said so) and nothing
                    // was written in that transaction: it ends now instead of
                    // waiting for Commit (it could only roll back). So does
                    // that of a CALL or compound statement that only read:
                    // one that may have written holds uncounted writes.
                    let failed = matches!(outcome, StreamOutcome::Error(_));
                    // Nor does one MariaDB commits nothing for, of MySQL's
                    // committing list (CACHE INDEX).
                    let only_read = engine == Engine::MySql
                        && kind.is_none()
                        && (safety::runs_a_program(stmt, engine) || crate::commits_nothing_on(stmt, &self.server_info().version));
                    if let Some(id) = guard_txn
                        && sent
                        && (failed || only_read)
                        && self.actor.usable()
                        && self.snapshot().txn.is_some_and(|t| {
                            guard_rollback_due(t.id == id, t.opened_by, t.writes.len(), t.writes.uncounted())
                        })
                        && {
                            if origin == Origin::User && engine == Engine::MySql {
                                self.keep_diagnostics(&outcome, sink.warnings()).await;
                            }
                            Box::pin(self.send_end(id, session::TxnEnd::Rollback(RollbackCause::Failed), Origin::Internal)).await.is_ok()
                        }
                        && failed
                    {
                        // A program may have written before it failed.
                        let said = if safety::runs_a_program(stmt, engine) { PROGRAM_ROLLED_BACK } else { GUARD_ROLLED_BACK };
                        note = Some(said.to_string());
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
        // The rows of a statement that failed past them, with what the error
        // did.
        let (outcome, kind) = match (sink.take_shown(), outcome) {
            (Some(rows), StreamOutcome::Error(mut said)) => {
                if self.snapshot().txn.is_some_and(|t| t.writes.aborted()) {
                    said.push('\n');
                    said.push_str(FAILED_SINCE);
                }
                let mut words = format!("The rows shown are not all: the server reported an error past them.\n{said}");
                if let Some(other) = sink.take_note() {
                    words = format!("{words}\n{other}");
                }
                sink.set_note(words);
                (rows, None)
            }
            (_, outcome) => (outcome, kind),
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
        // PostgreSQL, a COMMIT stopped while it waited for a standby: it has
        // committed, and answers so with a warning.
        if engine == Engine::Postgres && is_commit_of(stmt, purpose) {
            let unreplicated = matches!(outcome, StreamOutcome::Affected(_) | StreamOutcome::Rows { .. })
                && sink.notices().iter().any(|n| n.message.contains("synchronous replication"));
            // Every COMMIT replaces it: never a note of an earlier one.
            // Kept for the Commit bar's own COMMIT: a typed one says it with
            // its result.
            let by_bar = matches!(purpose, session::Purpose::End { .. });
            *self.commit_note.lock() = (unreplicated && by_bar).then(|| COMMITTED_UNREPLICATED.to_string());
            if unreplicated {
                sink.set_note(COMMITTED_UNREPLICATED.into());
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
        // A statement that failed after its first result did not succeed;
        // one with further result sets says so.
        let status = match (status, sink.more_error(), sink.more_sets()) {
            (Ok(_), Some(e), _) => Err(e.to_string()),
            (Ok(s), None, n) if n > 0 => Ok(format!("{s}, and {n} more result set{}", if n == 1 { "" } else { "s" })),
            (status, ..) => status,
        };
        let schema_may_have_changed =
            origin == Origin::User && status.is_ok() && sql::may_change_session_schema(stmt, engine);
        if recorded {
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
                self.history_agent(),
                history_run.take(),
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
        // Where the server says the error is (PostgreSQL's P field), read
        // before `status` dropped it; never one guessed from the message.
        if let StreamOutcome::Error(e) | StreamOutcome::Unknown(e) = &outcome {
            said.error_position = crate::DbError::parse(engine, e).position;
        }
        // A savepoint of the grid's edits is not listed, unless it failed.
        let listed = status.is_err() || UNLISTED.try_with(|_| ()).is_err();
        let output_read = if !listed {
            None
        } else if origin == Origin::User && purpose == session::Purpose::Statement {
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
        // One of Jnana's own statements after this one got no answer: said
        // with the result.
        if let Some(said) = self.unanswered_note() {
            note = Some(match note.take() {
                Some(other) => format!("{other}\n{said}"),
                None => said,
            });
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
        // Never behind an answer still outstanding (`outstanding`). Waited for
        // before the run is registered: nothing counts as in flight, or
        // against the time limit, while it waits, and nothing that waited is
        // ever told as maybe sent.
        if self.read_unanswered() {
            let before = self.actor.snapshot().epoch;
            let waited = self.answered().await;
            if waited == Waited::Stopped {
                said.cancelled_by = RUN.try_with(|r| r.stopped_waiting_by()).ok().flatten();
                return (StreamOutcome::Error(crate::RUN_STOPPED.into()), Some(ErrorKind::Refused));
            }
            if waited == Waited::Gone || !self.actor.usable() || self.actor.snapshot().epoch != before {
                sink.set_not_sent();
                // The ping it waited behind found the session gone: as for a
                // run on a session already lost, reconnect once, never send.
                let found_lost = waited == Waited::Ready
                    && purpose == session::Purpose::Statement
                    && !self.actor.usable()
                    && self.profile().reconnect == ReconnectMode::Automatic;
                let message = if found_lost { self.recover().await } else { outstanding::gone_unsent(&self.profile().display_name()) };
                return (StreamOutcome::Error(message), Some(ErrorKind::SessionLost));
            }
        }
        // Asked only while something waits to be settled: a statement is not
        // parsed for it otherwise.
        let ends = self.to_settle.lock().is_some()
            && (is_commit_of(stmt, purpose)
                || matches!(session::TxnStep::with(stmt, engine, false), session::TxnStep::RollsBack | session::TxnStep::RollsBackAndOpens));
        if ends && purpose != session::Purpose::Guard {
            if let Err(unsettled) = self.settle_before_end(is_commit_of(stmt, purpose)).await {
                return match unsettled {
                    UnsettledEnd::NotSent(why) => (StreamOutcome::Error(why), Some(ErrorKind::Refused)),
                    UnsettledEnd::Taken(why) | UnsettledEnd::Unanswered(why) => (StreamOutcome::Unknown(why), Some(ErrorKind::Server)),
                };
            }
        } else {
            self.settle_committed().await;
        }
        let open_before = self.snapshot().txn;
        let in_txn = open_before.as_ref().map(|t| t.id);
        // What that transaction held, and whether a failure already ended it
        // (PostgreSQL), for what is said after the statement.
        let held = open_before.as_ref().map(|t| (t.writes.len(), t.uncounted()));
        let aborted = open_before.as_ref().is_some_and(|t| t.aborted());
        drop(open_before);
        // A run the gate approved runs only on the session it approved it
        // for: checked with the backend's pick, under the session's lock.
        let approved = APPROVED.try_with(|e| *e).ok();
        // Oracle: not every statement of the committing list commits (CREATE,
        // DROP and TRUNCATE of a private temporary table don't), and its
        // words can't tell. The transaction's id before it, to compare.
        let txn_before = if engine == Engine::Oracle
            && in_txn.is_some()
            && purpose == session::Purpose::Statement
            && session::TxnStep::with(stmt, engine, false) == session::TxnStep::Commits
            && !sql::leading_keywords(stmt, 1).first().is_some_and(|w| w == "COMMIT")
        {
            self.local_txn_id().await
        } else {
            None
        };
        // MariaDB commits nothing for some of MySQL's committing list.
        // Only where there is an open one to keep, so that no other statement
        // is parsed for it.
        let kept_here = engine == Engine::MySql && in_txn.is_some() && crate::commits_nothing_on(stmt, &self.server_info().version);
        // Whether it commits the open transaction, known before it is sent:
        // a session that ends under it (lost, closed) then reports the
        // transaction's outcome unknown, never rolled back.
        let commits = (in_txn.is_some()
            && !kept_here
            && purpose != session::Purpose::Guard
            && crate::statement_commits(session::TxnStep::with(stmt, engine, self.autocommit_off()), purpose))
        .then(|| stmt.trim().to_string());
        let commits_sent = commits.is_some();
        let Some((run, epoch, backend)) = self.actor.start_run(approved, commits, || self.backend()) else {
            let name = self.profile().display_name();
            return (StreamOutcome::Error(gate::session_replaced_message(&name, None)), Some(ErrorKind::Refused));
        };
        self.writing.store(class != StatementClass::Read, Ordering::Relaxed);
        self.open_before.store(in_txn.is_some(), Ordering::Relaxed);
        *self.last_sent.lock() = (stmt.into(), in_txn.is_some(), Instant::now());
        // Reports the run finished if this future is dropped midway.
        let mut guard = session::RunGuard::new(&self.actor, run);
        let closing_guard = closes_guard(purpose, stmt);
        // A Stop meant for an earlier statement is not this one's.
        if let SessionBackend::Oracle(o) = &*self.backend() {
            o.clear_stop();
        }
        if !RUN.try_with(|r| r.statement_started(run, closing_guard)).unwrap_or(true) {
            // Dropped since the last check: nothing is sent.
            return (StreamOutcome::Error(crate::RUN_STOPPED.into()), Some(ErrorKind::Refused));
        }
        // Oracle has no session statement timeout, and MySQL's stops only a
        // SELECT: cancel from here, through the control lane (only its timer
        // is ever aborted). MariaDB's server stops every statement, so here
        // the timer is the net under it, later, and the message is the
        // server's.
        // Set once the timer asked the server to stop the statement.
        let timer_fired = Arc::new(AtomicBool::new(false));
        // A grid edit (bound values) ends by itself on Oracle also without
        // one: nothing else would end an answer that never comes.
        let edit_limit = (engine == Engine::Oracle
            && self.profile().statement_timeout.is_none()
            && input.bound.is_some_and(|b| !b.binds.is_empty()))
        .then(|| crate::limits::EDIT_ANSWER.get());
        // Never on a COMMIT or ROLLBACK ([`crate::limits`]).
        let ends_txn = matches!(purpose, session::Purpose::End { .. })
            || sql::leading_keywords(stmt, 1).first().is_some_and(|w| w == "COMMIT" || w == "ROLLBACK");
        let watchdog = match (caps.server_statement_timeout, self.profile().statement_timeout.or(edit_limit).filter(|_| !ends_txn)) {
            (false, Some(limit)) => {
                let grace = if self.server_info().version.starts_with("MariaDB") { MARIADB_TIMER_GRACE } else { Duration::ZERO };
                let me = self.shared.session(self.id);
                let fired = timer_fired.clone();
                let waiting = crate::run::RUN.try_with(Arc::clone).ok();
                Some(tokio::spawn(async move {
                    tokio::time::sleep(limit + grace).await;
                    if let Some(me) = me {
                        fired.store(true, Ordering::SeqCst);
                        // Never silently past its limit: whatever is not
                        // ended here is said.
                        match me.timeout_cancel(run, limit).await {
                            // Where nothing can ever tell the server to stop,
                            // the limit ends the wait itself, unless a change
                            // open before the statement would be undone: that
                            // is the person's to decide.
                            Some(why) => match waiting {
                                Some(waiting) if !me.change_was_open() => waiting.give_up(run, why),
                                _ => me.hold_past_limit(run, limit, PastLimit::Kept),
                            },
                            // The statement's end aborts this watchdog.
                            None => {
                                tokio::time::sleep(crate::run::CANCEL_DELIVERY).await;
                                me.hold_past_limit(run, limit, PastLimit::Asked);
                            }
                        }
                    }
                }))
            }
            _ => None,
        };
        // Only what can't write is cancelled at the row limit: a cancel can
        // take back the whole of an UPDATE … RETURNING, or of a SELECT of a
        // function that writes (#286). In doubt it is read to its end.
        let only_reads = class == StatementClass::Read && crate::bare_read::calls_nothing_that_writes(stmt, engine);
        let early_stop = if !only_reads || !caps.cancels_early_stop || (caps.cancel_aborts_txn && in_txn.is_some()) {
            // Cancelling inside a transaction would abort it: drained instead.
            None
        } else {
            Some(self.canceller())
        };
        // A cancel that can't reach the server (Esc, or the run's handle
        // dropped) stops the wait: the statement is left to the server and
        // the session's link is treated as lost (below).
        let stop = crate::run::RUN.try_with(Arc::clone).ok();
        // A CALL or compound statement: what MariaDB had written before it.
        let program = safety::runs_a_program(stmt, engine);
        let mariadb = engine == Engine::MySql && self.server_info().version.to_ascii_lowercase().contains("mariadb");
        let written_before = if program && mariadb { self.rows_written().await } else { None };
        // When the statement was really sent.
        let went = std::sync::OnceLock::<Instant>::new();
        // Found gone by the ping the statement waited behind.
        let gone_meanwhile = AtomicBool::new(false);
        let statement = async {
            // Never behind an answer still outstanding (`outstanding`).
            // (One of its own, sent since the run was registered.)
            let waited = self.answered().await;
            if waited == Waited::Stopped {
                return None;
            }
            if waited == Waited::Gone || !self.actor.usable() || self.actor.snapshot().epoch != epoch {
                gone_meanwhile.store(true, Ordering::SeqCst);
                return None;
            }
            let now = Instant::now();
            let _ = went.set(now);
            // What a resent cancel compares the server's age with.
            self.last_sent.lock().2 = now;
            // Marked as it goes out: whatever comes of it, it ran in there.
            let marks = origin == Origin::User && purpose == session::Purpose::Statement;
            self.actor.apply(session::Input::RunBy { by: self.run_party(), marks, wrote: false, unsure: false, setting: false });
            Some(backend.execute(stmt, binds, sink, early_stop.as_ref()).await)
        };
        let exec = match &stop {
            Some(r) => tokio::select! {
                biased;
                e = statement => Some(e),
                () = r.stop_wanted(run) => None,
            },
            None => Some(statement.await),
        };
        if let Some(w) = watchdog {
            w.abort();
        }
        // Jnana's own queries after it are not stopped with it.
        if let SessionBackend::Oracle(o) = &*backend {
            o.clear_stop();
        }
        if matches!(exec, Some(None)) {
            // Stopped while waiting: nothing was sent.
            let _ = RUN.try_with(|r| r.statement_ended());
            if gone_meanwhile.load(Ordering::SeqCst) {
                sink.set_not_sent();
                let message = outstanding::gone_unsent(&self.profile().display_name());
                return (StreamOutcome::Error(message), Some(ErrorKind::SessionLost));
            }
            return (StreamOutcome::Error(crate::RUN_STOPPED.into()), Some(ErrorKind::Refused));
        }
        if exec.is_none() && went.get().is_none() {
            // Stopped, and the server is out of reach: nothing was sent. A
            // change open is no price for that: the connection stays.
            if in_txn.is_some() {
                let _ = RUN.try_with(|r| r.statement_ended());
                return (StreamOutcome::Error(crate::RUN_STOPPED.into()), Some(ErrorKind::Refused));
            }
            self.abort_outstanding();
            let b = backend.clone();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(2), b.close()).await;
            });
            let _ = RUN.try_with(|r| r.statement_ended());
            let message = format!("Not run: {} didn’t answer, so the connection was closed.", self.profile().display_name());
            return (StreamOutcome::Error(self.set_aside(message, cancelled_end(stop.as_ref()))), Some(ErrorKind::SessionLost));
        }
        let exec = exec.flatten();
        let gave_up = exec.is_none();
        // The answer is in: from here no cancel of this statement is sent,
        // and one on its way is waited for, so that it can't land on what
        // Jnana sends next. `quiet`: none is left travelling.
        *self.answered_run.lock() = Some(run);
        let quiet = !gave_up && tokio::time::timeout(limits::SESSION_STEP.get(), self.cancels.write()).await.is_ok();
        // Read before anything else is sent on this backend.
        let answer = backend.last_answer();
        if gave_up {
            // Its socket goes now (half a reply is all it would read).
            let b = backend.clone();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(2), b.close()).await;
            });
        }
        sink.flush().await;
        let mut outcome = match exec {
            Some(Ok(Exec::Rows)) => StreamOutcome::Rows { count: sink.row_count(), truncated: sink.truncated() },
            Some(Ok(Exec::Affected(n))) => StreamOutcome::Affected(n),
            Some(Ok(Exec::Error(e))) => StreamOutcome::Error(e),
            Some(Err(e)) => StreamOutcome::Error(format!("{e:#}")),
            // Nothing could tell the server to stop.
            None if stop.as_ref().is_some_and(|r| r.given_up(run).is_some()) => {
                let why = stop.as_ref().and_then(|r| r.given_up(run));
                StreamOutcome::Error(cannot_stop_message(why.as_ref(), commits_sent, self.commits_itself(), in_txn.is_some(), class != StatementClass::Read))
            }
            // Oracle's break went out and nothing answered it.
            None if stop.as_ref().is_some_and(|r| r.broke(run)) => {
                let name = self.profile().display_name();
                let words = cancel_unanswered_message(&name, self.cancels_by_break());
                StreamOutcome::Error(closed_over(words, self.commits_itself(), commits_sent, in_txn.is_some()))
            }
            None => {
                let name = self.profile().display_name();
                StreamOutcome::Error(closed_over(cancel_unreached_message(&name), self.commits_itself(), commits_sent, in_txn.is_some()))
            }
        };
        // PostgreSQL answers the COMMIT of a failed transaction with the tag
        // ROLLBACK and no error. Only the tag COMMIT is a commit: whatever
        // else was asked and came back ROLLBACK did not do what it says.
        let rolled_back_instead = answer.tags.iter().any(|t| t == "ROLLBACK")
            && !matches!(outcome, StreamOutcome::Error(_) | StreamOutcome::Unknown(_))
            && !matches!(sql::leading_keywords(stmt, 1).first().map(String::as_str), Some("ROLLBACK" | "ABORT"));
        if rolled_back_instead {
            let words = if aborted { COMMIT_ROLLED_BACK } else { COMMIT_ANSWERED_ROLLBACK };
            outcome = StreamOutcome::Error(words.into());
        }
        // Strict: what was to end the transaction by committing it is done
        // only where the server says so by name. Any other answer, or none,
        // leaves it unknown.
        let unconfirmed = engine == Engine::Postgres
            && in_txn.is_some()
            && !rolled_back_instead
            && !matches!(outcome, StreamOutcome::Error(_) | StreamOutcome::Unknown(_))
            && committed_tag(stmt).is_some_and(|tag| !answer.tags.iter().any(|t| t == tag));
        if unconfirmed {
            outcome = StreamOutcome::Error("The server didn’t answer it with COMMIT.".into());
        }
        // MySQL's SLEEP answers 1 when interrupted, with no error: a read that
        // was stopped is never told as done. (A write it was part of did
        // happen, and stays told as it is.) The server worded nothing, so the
        // words are Jnana's own.
        let mut interrupted = false;
        if engine == Engine::MySql
            && !mariadb
            && !matches!(outcome, StreamOutcome::Error(_))
            && !safety::is_write(stmt, engine)
            && crate::engine::mysql::dialect::calls_sleep(stmt)
        {
            let limit = self.profile().statement_timeout;
            if timer_fired.load(Ordering::SeqCst) || limit.is_some_and(|l| went.get().is_some_and(|sent| sent.elapsed() >= l)) {
                outcome = StreamOutcome::Error(SLEEP_TIMED_OUT.into());
            } else if stop.as_ref().is_some_and(|r| r.cancel_asked(run)) {
                outcome = StreamOutcome::Error(SLEEP_CANCELLED.into());
                interrupted = true;
            }
        }
        // A wait the statement's time limit ended: the limit is named.
        if edit_limit.is_none()
            && timer_fired.load(Ordering::SeqCst)
            && let Some(limit) = self.profile().statement_timeout
            && let StreamOutcome::Error(e) = &mut outcome
        {
            // After the server's words: what it is is read from their start.
            *e = format!("{e}\nThe statement timeout of {} s ran out.", limit.as_secs());
        }
        // Jnana's own break, not the user's Stop: said so.
        if let Some(limit) = edit_limit
            && timer_fired.load(Ordering::SeqCst)
            // Left running: whatever ended it was not Jnana.
            && self.past_limit.lock().as_ref().is_none_or(|(held, _, kept)| *held != run || !*kept)
            && let StreamOutcome::Error(e) = &mut outcome
        {
            *e = format!("No answer within {} seconds (is the row locked by another session?), so Jnana stopped the statement. {e}", limit.as_secs());
        }
        // An error past the rows kept: the statement failed, whatever was
        // shown. Judged as a failure from here on, by `exec` too, which then
        // gives the rows back with it.
        if matches!(outcome, StreamOutcome::Rows { .. })
            && let Some(error) = sink.late_error().map(str::to_string)
        {
            sink.keep_shown(std::mem::replace(&mut outcome, StreamOutcome::Error(error)));
        }
        let failed = matches!(outcome, StreamOutcome::Error(_));
        // A failure on a link that no longer answers is the link's loss. The
        // check is bounded: a dead link that is not yet closed never holds
        // the run.
        let lost = gave_up
            || (failed && !rolled_back_instead && !unconfirmed && !self.answers_after_failure(&backend, PING_AFTER_FAILURE, in_txn.is_some()).await);
        // MySQL: the statement's warnings, read now. Any query Jnana sends
        // after it (the autocommit read, the transaction check) may replace
        // the server's list, and a failed one puts its own error there.
        // (As `last_warnings`: every user statement replaces them.)
        if engine == Engine::MySql && origin == Origin::User {
            let rows = if sink.warnings() > 0 && !lost {
                match self.session_rows("SHOW WARNINGS").await {
                    Ok(rs) => diagnostics_rows(&rs),
                    Err(_) => Vec::new(),
                }
            } else {
                Vec::new()
            };
            *self.warning_rows.lock() = rows;
        }
        // After the warnings: this read would replace them.
        let changed = if program && engine == Engine::MySql && !failed && !lost {
            let wrote = match written_before {
                Some(before) => self.rows_written().await.and_then(|after| after.checked_sub(before)),
                None => None,
            };
            let changed = program::Changed::of(wrote, &outcome);
            if let Some(said) = changed.correct(mariadb, &mut outcome, sink) {
                let said = match sink.take_note() {
                    Some(other) => format!("{other}\n{said}"),
                    None => said.to_string(),
                };
                sink.set_note(said);
            }
            Some(changed)
        } else {
            None
        };
        guard.disarm();
        // Who asked to stop it, if it didn't complete: a statement that
        // finished before the cancel took is not "stopped".
        // A cancel Jnana worded itself: typed, not told by its text.
        let own_cancel = interrupted || sink.cancelled();
        said.cancelled_here = own_cancel;
        if own_cancel {
            let _ = RUN.try_with(|r| r.end_here(run));
        }
        if failed || gave_up || own_cancel {
            said.cancelled_by = RUN.try_with(|r| r.stopped_by(run)).ok().flatten();
        }
        let _ = RUN.try_with(|r| r.statement_ended());
        let autocommit_off = self.autocommit_off();
        let mut step = session::TxnStep::with(stmt, engine, autocommit_off);
        // Oracle, a statement of the committing list: the server says whether
        // the same transaction is still open, whatever the statement's words.
        // Gone after a failure, it was committed before the statement ran;
        // not to be asked, nothing is claimed until the server answers.
        // The error is judged first: one that speaks of a rollback (the
        // commit before the DDL refused) is told as that, and the step stays.
        let mut committed_first = false;
        let mut unsettled = None;
        let refused = matches!(&outcome, StreamOutcome::Error(e)
            if sql::server_rolled_back(engine, e) || sql::failed_commit_rolled_back(engine, e));
        let unproven = matches!(&outcome, StreamOutcome::Error(e) if sql::commit_unproven(engine, e));
        if let Some(Some(before)) = &txn_before
            && !lost
            && !refused
        {
            let mut after = self.local_txn_id().await;
            if after.is_none() {
                // A break that came late is spent on the first asking.
                after = self.local_txn_id().await;
            }
            match after {
                Some(Some(id)) if id == *before => step = session::TxnStep::Kept,
                Some(_) => committed_first = failed,
                None => {
                    step = session::TxnStep::Kept;
                    unsettled = Some(before.clone());
                }
            }
        }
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
        // MySQL, MariaDB: a statement of the committing list commits first.
        // Where its own answer (no round trip) still reports a transaction,
        // that is the next one. UNLOCK TABLES alone commits only if tables
        // were locked: an open one is then the same. Nor do MariaDB's
        // `kept_here` statements commit.
        if engine == Engine::MySql
            && !failed
            && !lost
            && purpose == session::Purpose::Statement
            && in_txn.is_some()
            && !is_commit_of(stmt, purpose)
            && step == session::TxnStep::Commits
            && self.server_flag(false).await == Some(true)
        {
            step = match sql::first_keyword(stmt).as_str() {
                _ if kept_here => session::TxnStep::Kept,
                "UNLOCK" => session::TxnStep::Kept,
                _ => session::TxnStep::CommitsAndOpens,
            };
        }
        // MySQL: the sql_mode may be another now, and with it how the
        // server reads the next statement (the user's or an agent's SET, or
        // a prepared one).
        if engine == Engine::MySql && !lost && purpose != session::Purpose::Guard && crate::engine::mysql::dialect::may_set_sql_mode(stmt) {
            let mode = self.session_row("SELECT @@session.sql_mode").await.ok().and_then(|row| row.first().cloned().flatten());
            if let SessionBackend::MySql(b) = &*backend {
                b.note_sql_mode(mode.as_deref());
            }
        }
        // A program that changed nothing is a read: it opens nothing and is
        // no write of the transaction's (which it may still have ended).
        let (class, step) = match changed {
            Some(program::Changed::Nothing) => (StatementClass::Read, session::TxnStep::None),
            _ => (class, step),
        };
        // What changed the server at once (SET GLOBAL, KILL) is no write of
        // a transaction: none is opened, and an open one doesn't count it.
        let (class, step) = if engine.dialect().at_once_verb(stmt).is_some() {
            (StatementClass::Read, session::TxnStep::None)
        } else {
            (class, step)
        };
        // A COMMIT of the open transaction that failed: what became of it.
        let commit_failed = match &outcome {
            _ if rolled_back_instead => Some(CommitVerdict::RolledBack),
            _ if unconfirmed => Some(CommitVerdict::Unknown),
            StreamOutcome::Error(e) if failed && !lost && in_txn.is_some() && is_commit_of(stmt, purpose) => {
                Some(self.commit_verdict(e).await)
            }
            _ => None,
        };
        if let (Some(verdict), StreamOutcome::Error(e)) = (commit_failed, &mut outcome) {
            *e = commit_words(engine, verdict, e);
            if verdict == CommitVerdict::Unknown {
                outcome = StreamOutcome::Unknown(e.clone());
            }
        }
        // MySQL, MariaDB: an error says nothing of the transaction. A
        // statement that commits by itself (ALTER TABLE …) has committed
        // what was open also when it then failed or was stopped, and an error
        // may have rolled all of it back, savepoints too. So after any error
        // in a transaction, also one with only reads or locks in it, the
        // server is asked, and believed (one more trip only where none is
        // open; asking opens none).
        let held_changes = held.is_some_and(|(writes, uncounted)| writes > 0 || uncounted);
        let asked = if engine == Engine::MySql
            && !lost
            && failed
            && in_txn.is_some()
            && !said.in_read_guard
            && commit_failed.is_none()
            && purpose == session::Purpose::Statement
        {
            Some(self.server_flag(true).await)
        } else {
            None
        };
        // What became of those changes, where the transaction is gone and
        // the error didn't roll it back itself.
        let mut gone = None;
        // None open after an error of a statement that can't commit.
        let mut rolled_all = false;
        if committed_first {
            gone = Some(if unproven { Gone::Unsure } else { Gone::Committed });
            if held_changes && let StreamOutcome::Error(e) = &mut outcome {
                e.push('\n');
                if unproven {
                    e.push_str(NONE_OPEN_UNSURE);
                } else {
                    e.push_str(&committed_before_words(own_cancel || said.cancelled_by.is_some()));
                }
            }
        }
        if let Some(before) = &unsettled {
            let words = "Your earlier changes may still be open here, or already saved by this statement: Jnana asks the server once it answers.";
            match &mut outcome {
                StreamOutcome::Error(e) => {
                    e.push('\n');
                    e.push_str(words);
                }
                _ => {
                    let note = match sink.take_note() {
                        Some(other) => format!("{other}\n{words}"),
                        None => words.to_string(),
                    };
                    sink.set_note(note);
                }
            }
            // `None`: gone would not prove it committed.
            let settled = match failed {
                _ if unproven => None,
                true => Some(committed_before_words(own_cancel || said.cancelled_by.is_some())),
                false => Some("This statement committed the open transaction, as the server answered later.".to_string()),
            };
            self.ask_once_answered(stmt, settled, Some(before.clone()));
        }
        if let (Some(open), StreamOutcome::Error(e)) = (asked, &mut outcome)
            && open != Some(true)
        {
            let commits_itself = matches!(step, session::TxnStep::Commits | session::TxnStep::CommitsAndOpens);
            // The server couldn't be asked because it isn't answering: that
            // proves nothing, and the transaction stays as it was. One that
            // commits by itself may have committed: the server is asked
            // again once it answers.
            let silent = open.is_none() && self.read_unanswered();
            // The error is judged first.
            // With a statement that commits by itself a rollback proves
            // nothing: its implicit commit may have gone through first.
            let cant_commit =
                matches!(sql::first_keyword(stmt).as_str(), "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "WITH");
            let rolled = !commits_itself && (sql::server_rolled_back(engine, e) || open == Some(false) && cant_commit);
            rolled_all = rolled && open == Some(false);
            // A wait that ran out doesn't leave open what a statement that
            // commits by itself had already saved, before it waited.
            let unproven = sql::commit_unproven(engine, e) && !(commits_itself && e.starts_with("ERROR 1205 "));
            gone = match open {
                _ if rolled => None,
                // Nothing counted that could be saved or lost: nothing to
                // tell, and a silent server proves nothing.
                None if !held_changes => None,
                Some(false) if commits_itself && !unproven => Some(Gone::Committed),
                Some(false) => Some(Gone::Unsure),
                None if silent => None,
                _ => Some(Gone::Unanswered),
            };
            let said = match gone {
                Some(Gone::Committed) => Some(committed_before_words(stopped_statement(e))),
                Some(Gone::Unsure) => Some(NONE_OPEN_UNSURE.to_string()),
                Some(Gone::Unanswered) => Some("Whether the earlier changes were committed is unknown.".to_string()),
                None if silent && commits_itself && !rolled => {
                    let settled = (!unproven).then(|| committed_before_words(stopped_statement(e)));
                    self.ask_once_answered(stmt, settled, None);
                    Some("Your earlier changes may still be open here, or already saved by this statement: Jnana asks the server once it answers.".to_string())
                }
                None => None,
            };
            // Never quiet where something of the person's may be open or
            // gone: also with no write counted (a lock, an unseen write).
            let said = said.filter(|_| held_changes).or_else(|| {
                let theirs = self.snapshot().txn.is_some_and(|t| session::persons_stake(&t.writes));
                (open.is_none() && !rolled && theirs).then(|| OPEN_NOT_KNOWN.to_string())
            });
            if let Some(said) = said {
                e.push('\n');
                e.push_str(&said);
            }
        }
        // Phase 14n: what the server says about the transaction now. Not
        // after a failed COMMIT: "none open" would read as committed. MySQL
        // and MariaDB say it in every answer that isn't an error. Never
        // inside Jnana's read guard: the answer would be the guard's
        // transaction, which ends next, and the session would keep it (a
        // misspelled verb leaving a "transaction" that was never opened).
        // A cancel was asked of this statement: Jnana asks the server nothing
        // that such a cancel could abort, beyond what its answer said.
        let cancelled = timer_fired.load(Ordering::SeqCst) || RUN.try_with(|r| r.cancel_asked(run)).unwrap_or(false);
        // Whether it may have written, with nobody able to say.
        let mut unsure = false;
        // Whether its transaction has failed since it answered.
        let mut failed_since = false;
        let server = if rolled_back_instead {
            // COMMIT AND CHAIN: the next transaction is open already.
            (answer.status == Some(b'T')).then_some(session::ServerTxn::Open { wrote: false })
        } else if lost
            || said.in_read_guard
            || commit_failed.is_some()
            || gone.is_some()
            || unsettled.is_some()
            || !session::ServerTxn::worth_asking(class, step, purpose, in_txn.is_some())
        {
            None
        } else if engine == Engine::Postgres {
            // The server's own status, sent with the answer, is the truth
            // about the block; only whether it wrote is asked, in a block.
            match answer.status {
                Some(b'I') => Some(session::ServerTxn::None),
                Some(b'E') => {
                    // The statement was fine and its transaction isn't: said.
                    failed_since = !failed;
                    Some(session::ServerTxn::Aborted)
                }
                Some(_) if quiet && !cancelled => {
                    let asked = self.server_txn().await;
                    if backend.last_answer().status == Some(b'E') {
                        failed_since = true;
                        Some(session::ServerTxn::Aborted)
                    } else {
                        unsure = asked.is_none();
                        asked.or(Some(session::ServerTxn::Open { wrote: false }))
                    }
                }
                Some(_) => {
                    unsure = true;
                    Some(session::ServerTxn::Open { wrote: false })
                }
                None => None,
            }
        } else if engine == Engine::Oracle {
            match (quiet, self.server_txn().await) {
                // A break that came late is spent on the first asking.
                (true, None) if cancelled => self.server_txn().await,
                (_, answered) => answered,
            }
        } else {
            // MySQL, MariaDB: the status flag of the server's last packet,
            // after an error the ping's. A transaction that has gone after an
            // error is judged above (`asked`).
            match self.server_flag(false).await {
                Some(true) => Some(session::ServerTxn::Open { wrote: false }),
                Some(false) if !failed => Some(session::ServerTxn::None),
                _ => None,
            }
        };
        let statement = match input.bound {
            // Writes and refusals show the values, not bare placeholders.
            Some(b) => b.logged(engine, self.literal_style()),
            // As typed, when the console wrapped it (a bind-variable block).
            None => input.typed.unwrap_or(stmt).trim().to_string(),
        };
        // MySQL, MariaDB: its error says nothing of what its implicit commit
        // saved.
        let self_committing = engine == Engine::MySql
            && matches!(step, session::TxnStep::Commits | session::TxnStep::CommitsAndOpens)
            && !is_commit_of(stmt, purpose);
        // The server's answer outranks what the error's words suggest.
        let server_rolled_back = commit_failed == Some(CommitVerdict::RolledBack)
            || (commit_failed.is_none() && !self_committing && asked != Some(Some(true)) && gone.is_none()
                && matches!(&outcome, StreamOutcome::Error(e)
                    if !lost && (sql::server_rolled_back(engine, e)
                        // A COMMIT's, or the commit a statement runs first.
                        || (matches!(step, session::TxnStep::Commits | session::TxnStep::CommitsAndOpens)
                            && sql::failed_commit_rolled_back(engine, e)))))
            // A deadlock part-way through a CALL's results.
            || sink.more_error().is_some_and(|e| sql::server_rolled_back(engine, e))
            // PostgreSQL's PREPARE TRANSACTION that failed and left no block:
            // the server rolled it back.
            || (engine == Engine::Postgres && failed && !lost && answer.status == Some(b'I') && sql::prepared_as(stmt).is_some())
            || rolled_all;
        said.rolled_back_all = engine == Engine::MySql && server_rolled_back && in_txn.is_some();
        // EXPLAIN ANALYZE of a write ran it: its rows are the plan's lines,
        // not rows changed, and how many changed isn't told.
        let explained = class == StatementClass::Write && matches!(sql::first_keyword(&statement).as_str(), "EXPLAIN" | "ANALYZE");
        // A read that calls nothing that could write.
        let bare = class == StatementClass::Read && crate::bare_read::calls_nothing_that_writes(stmt, engine);
        // Only a read that calls something can have written unseen.
        let unsure = unsure && class == StatementClass::Read && stmt.contains('(') && !bare && !failed;
        // "This transaction wrote" is said of the transaction, whoever's
        // statement it follows. It is this one's only where it can have made
        // it so: not a read that calls nothing, not a statement that failed
        // and was undone, and, where the transaction had written already so
        // that no change can be seen, only a read that calls something.
        // (Savepoint statements: `StatementFinished` knows them.)
        let told = matches!(server, Some(session::ServerTxn::Open { wrote: true }));
        let wrote_before = self.snapshot().txn.is_some_and(|t| {
            Some(t.id) == in_txn && (t.held().server_wrote || !t.writes.is_empty() || t.writes.uncounted())
        });
        let server = if told && class != StatementClass::Transaction {
            let its_own = !bare
                && (!failed || safety::runs_a_program(stmt, engine))
                && (!wrote_before || class == StatementClass::Read);
            Some(session::ServerTxn::Open { wrote: its_own })
        } else {
            server
        };
        if failed_since {
            let note = match sink.take_note() {
                Some(other) => format!("{other}\n{FAILED_SINCE}"),
                None => FAILED_SINCE.to_string(),
            };
            sink.set_note(note);
        }
        if !failed
            && engine == Engine::Postgres
            && in_txn.is_some()
            && let Some(name) = sql::prepared_as(stmt)
        {
            let words = format!(
                "The open transaction is prepared as {name}: it is neither committed nor rolled back, to be finished by COMMIT PREPARED {name} or ROLLBACK PREPARED {name}."
            );
            let note = match sink.take_note() {
                Some(other) => format!("{other}\n{words}"),
                None => words,
            };
            sink.set_note(note);
        }
        // Whether the person's statement may have left a change behind: a
        // write, one the server or the program's result says wrote (a
        // function behind a SELECT), or a CALL or block that failed part-way.
        // When unsure it is the person's.
        let may_have_written = (!failed && matches!(class, StatementClass::Write | StatementClass::Ddl))
            || matches!(server, Some(session::ServerTxn::Open { wrote: true }))
            || changed == Some(program::Changed::Uncounted)
            || unsure
            || (failed && safety::runs_a_program(stmt, engine))
            // MySQL doesn't say whether a transaction wrote, so a function
            // called in a SELECT may have; a listed built-in can't.
            || (engine == Engine::MySql && stmt.contains('(') && !crate::bare_read::calls_nothing_that_writes(stmt, engine));
        // Oracle: rows locked are a transaction of the person's to end, also
        // where the server gives it no id (#268).
        let server = match server {
            Some(session::ServerTxn::Open { .. }) => server,
            _ if engine == Engine::Oracle && !failed && !lost && session::takes_locks(stmt, class) => {
                Some(session::ServerTxn::Open { wrote: false })
            }
            server => server,
        };
        // Settled by the outcome: what of theirs may now be in it.
        let marks = origin == Origin::User && purpose == session::Purpose::Statement;
        // A read that may have written, by how much nobody can say; a setting
        // of the session, which PostgreSQL takes back with a rollback.
        // Also a setting worked out by a function (`SET @id = f()`).
        let doubt = !failed
            && may_have_written
            && (class == StatementClass::Read && !bare || class == StatementClass::Session && stmt.contains('('));
        let setting = !failed && engine == Engine::Postgres && class == StatementClass::Session && {
            let words = sql::leading_keywords(stmt, 2);
            words.first().is_some_and(|w| w == "RESET" || w == "SET")
                && !words.get(1).is_some_and(|w| w == "TRANSACTION" || w == "CONSTRAINTS")
        };
        self.actor.apply(session::Input::RunBy { by: self.run_party(), marks, wrote: may_have_written, unsure: doubt, setting });
        let applied = self.actor.apply(session::Input::StatementFinished {
            run,
            statement,
            class,
            step,
            origin,
            purpose,
            ok: !failed,
            // A write with RETURNING comes back as rows: those it changed.
            // A CALL's rows are what it read.
            rows_changed: match (changed, &outcome) {
                (Some(program::Changed::Counted(n)), _) => n,
                (Some(_), _) => 0,
                (None, StreamOutcome::Affected(n)) => *n,
                (None, StreamOutcome::Rows { count, .. }) if matches!(class, StatementClass::Write) && !program && !explained => *count as u64,
                _ => 0,
            },
            server_rolled_back,
            server,
        });
        *end_gone = applied.gone;
        // A write that failed may have left the transaction its id too.
        if engine != Engine::MySql && (told || failed && in_txn.is_some()) {
            self.actor.apply(session::Input::ServerWrote);
        }
        match gone {
            Some(Gone::Committed) => {
                self.actor.apply(session::Input::CommittedBefore);
            }
            // Never told as rolled back, nor left open to be "rolled back".
            Some(Gone::Unsure | Gone::Unanswered) => {
                self.actor.apply(match gone {
                    Some(Gone::Unsure) => session::Input::EndedUnseen,
                    _ => session::Input::CommitUnknown { statement: stmt.trim().to_string() },
                });
                // It may still hold them: the next COMMIT must not save them.
                // Not while the server is silent: nothing is closed by time.
                if gone == Some(Gone::Unanswered)
                    && !self.read_unanswered()
                    && let StreamOutcome::Error(e) = &mut outcome
                {
                    e.push('\n');
                    e.push_str(self.close_after_unknown(epoch).await);
                }
            }
            None => {}
        }
        if commit_failed == Some(CommitVerdict::Unknown) {
            self.actor.apply(session::Input::CommitUnknown { statement: stmt.trim().to_string() });
            // The server may still hold that transaction: the next COMMIT
            // on this connection would save its changes too.
            if let StreamOutcome::Unknown(e) = &mut outcome {
                e.push('\n');
                e.push_str(self.close_after_unknown(epoch).await);
            }
        }
        // It may have written and nobody can say how much: no number.
        // A CALL that failed half way on MySQL may have left changes, which
        // no one counted. (Not in a transaction Jnana opened for it alone.)
        let half = failed
            && engine == Engine::MySql
            && safety::runs_a_program(stmt, engine)
            && self.snapshot().txn.is_some_and(|t| t.opened_by != session::TxnOrigin::Confirming || !t.writes.is_empty());
        if changed == Some(program::Changed::Uncounted) || unsure || half || explained && !failed {
            self.actor.apply(session::Input::WritesUncounted);
        }
        // The transaction it ran in (Activity marks its rows with that
        // transaction's fate later): the one open when it was sent, else
        // the one it opened.
        let open_after = self.snapshot().txn.map(|t| t.id);
        said.txn = crate::statement_txn(in_txn, open_after);
        // Not the one Jnana opened for a program that then changed nothing:
        // it ends at once (`exec`), and the read isn't "rolled back".
        if changed == Some(program::Changed::Nothing)
            && self.snapshot().txn.is_some_and(|t| guard_rollback_due(true, t.opened_by, t.writes.len(), t.writes.uncounted()))
        {
            said.txn = None;
        }
        // What the statement did to a transaction that its own words and the
        // server's answer don't say (MySQL, MariaDB, Oracle).
        if !lost && !server_rolled_back && gone.is_none() && purpose == session::Purpose::Statement && origin == Origin::User && engine != Engine::Postgres {
            let verb = sql::leading_keywords(stmt, 1).into_iter().next().unwrap_or_default();
            let ends = matches!(step, session::TxnStep::Commits | session::TxnStep::RollsBack);
            let what = |writes: usize, uncounted: bool| match writes {
                _ if uncounted => "writes not counted".to_string(),
                1 => "1 write".to_string(),
                n => format!("{} writes", crate::fmt::count(n as u64)),
            };
            let told = match (verb.as_str(), held) {
                ("COMMIT", None) if ends && !failed => Some("No transaction was open, so there was nothing to commit.".to_string()),
                ("ROLLBACK", None) if ends && !failed => Some("No transaction was open, so there was nothing to roll back.".to_string()),
                ("COMMIT" | "END" | "ROLLBACK", _) => None,
                // The session's autocommit has its own note (above); SET
                // PASSWORD and SET DEFAULT ROLE are told below.
                ("SET", _) if engine == Engine::MySql && crate::engine::mysql::dialect::autocommit_set(stmt).is_some() => None,
                // DDL, or MySQL's BEGIN: it committed what was open, also
                // when the statement itself then failed.
                (_, Some((writes, uncounted)))
                    if (writes > 0 || uncounted)
                        && matches!(step, session::TxnStep::Commits | session::TxnStep::CommitsAndOpens)
                        && open_after != in_txn =>
                {
                    Some(format!("This statement committed the open transaction ({}).", what(writes, uncounted)))
                }
                // A procedure or block with a COMMIT or ROLLBACK of its own:
                // the server only says that none is open any more, not which.
                (_, Some((writes, uncounted))) if (writes > 0 || uncounted) && step_ends_nothing(step) && open_after != in_txn => {
                    Some(format!(
                        "This statement ended the open transaction ({}) with a COMMIT or ROLLBACK of its own. The server doesn't say which: whether those changes were committed is unknown, so check what was saved.",
                        what(writes, uncounted)
                    ))
                }
                _ => None,
            };
            if let Some(told) = told {
                let told = match sink.take_note() {
                    Some(other) => format!("{other}\n{told}"),
                    None => told,
                };
                sink.set_note(told);
            }
        }
        // PostgreSQL answers a COMMIT in a failed transaction with ROLLBACK
        // and no error: the statement did not do what it says.
        let refused_commit = aborted
            && engine == Engine::Postgres
            && matches!(purpose, session::Purpose::Statement | session::Purpose::End { end: session::TxnEnd::Commit, .. })
            && matches!(step, session::TxnStep::Commits | session::TxnStep::CommitsAndOpens);
        match outcome {
            StreamOutcome::Error(e) if lost => {
                let in_flight = (purpose != session::Purpose::Guard).then(|| in_flight_of(stmt, step, purpose, in_txn));
                said.note = in_flight.as_ref().map(crate::lost_note);
                // Why, as far as it is known: said before the loss is.
                let end = if gave_up {
                    if timer_fired.load(Ordering::SeqCst) { session::SessionEnd::TimeLimit } else { cancelled_end(stop.as_ref()) }
                } else if self.tunnel_closed() {
                    session::SessionEnd::TunnelClosed
                } else {
                    self.driver_cut().unwrap_or_else(|| session::SessionEnd::told_by_server(engine, &e))
                };
                // Kept past a reconnect, which clears the session's own.
                *self.last_end.lock() = Some((epoch, end.clone()));
                self.actor.apply(session::Input::Ending { end, epoch });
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
                // Said plainly: the link went while the statement ran. The
                // driver's own words for that stay in Activity.
                let e = if crate::error::is_closed_connection(&e) { crate::error::SERVER_CLOSED.to_string() } else { e };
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
            StreamOutcome::Error(e) if sink.not_sent() => (StreamOutcome::Error(e), Some(ErrorKind::Refused)),
            StreamOutcome::Error(e) if own_cancel => (StreamOutcome::Error(e), Some(ErrorKind::Cancelled)),
            StreamOutcome::Error(e) => (StreamOutcome::Error(e), Some(ErrorKind::Server)),
            StreamOutcome::Unknown(e) => (StreamOutcome::Unknown(e), Some(ErrorKind::OutcomeUnknown)),
            _ if refused_commit => (StreamOutcome::Error(COMMIT_ROLLED_BACK.into()), Some(ErrorKind::Server)),
            ok => (ok, None),
        }
    }

    /// The agent History credits the statement running now to, if any.
    fn history_agent(&self) -> Option<crate::AgentNote> {
        crate::current_run_agent().or_else(|| self.agent_tag.as_ref().and_then(|t| t.active_note()))
    }

    /// The Oracle statement timeout ran out for `run`: cancel it. A cancel
    /// that didn't go (the cancel connection can't open) is said once, with
    /// the reason, and tried again for as long as the statement runs.
    /// `Some`: nothing can ever send it, so the wait is to be ended.
    async fn timeout_cancel(self: &Arc<Self>, run: session::RunId, limit: Duration) -> Option<CancelUnavailable> {
        loop {
            // On a task of its own: the statement's end aborts the watchdog,
            // and a request on its way must still be waited for.
            let on = self.clone();
            let sent = crate::runtime().spawn(async move { on.cancel_running(run).await }).await;
            let why = match sent.unwrap_or_else(|e| Err(CancelError::Failed(e.to_string()))) {
                Ok(()) | Err(CancelError::NotRunning) => return None,
                // A fetch is under way: the loop stops once it returns, so
                // the connection isn't given up for want of a cancel.
                Err(CancelError::Unavailable(_)) if self.fetch_under_way() => {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    continue;
                }
                Err(CancelError::Unavailable(u)) if !matches!(u, CancelUnavailable::LaneFailed { .. }) => return Some(u),
                Err(e) => e.to_string(),
            };
            self.hold_past_limit(run, limit, PastLimit::Retrying(&why));
            if !self.timeout_warned.swap(true, Ordering::SeqCst) {
                self.tracer.record(Origin::Internal, "-- statement timeout: the cancel didn’t go", Instant::now(), Err(why));
            }
            tokio::time::sleep(limits::CANCEL_AGAIN.get()).await;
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
                // No answer: the statement's result stands and `exec` says
                // so; nothing of the user's runs before the check has.
                Err(_) if self.read_unanswered() => {
                    self.recheck_due.store(true, Ordering::Relaxed);
                    return Ok(None);
                }
                Ok(v) => v,
                Err(e) => {
                    let said = safety::recheck_failed_message(&e);
                    return Err(self.set_aside(said.clone(), session::SessionEnd::SetAside(Some(said))));
                }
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
                Err(e) => {
                    let said = safety::restore_failed_message(&check, &e);
                    Err(self.set_aside(said.clone(), session::SessionEnd::SetAside(Some(said))))
                }
            };
        }
        Ok(None)
    }

    /// Runs the safety check that got no answer, once the old one is in.
    /// False while it still can't be told; a check that fails sets the
    /// session aside.
    async fn verify_safety(&self) -> bool {
        if self.answered().await != Waited::Ready {
            return false;
        }
        self.recheck_due.store(false, Ordering::Relaxed);
        let _ = Box::pin(self.recheck_safety()).await;
        !self.recheck_due.load(Ordering::Relaxed)
    }

    /// MySQL: keeps what the server lists for the statement that just ran
    /// (`outcome`, counting `warnings`), before a ROLLBACK of Jnana's empties
    /// it. A failed one counts none, and its error is on the list.
    async fn keep_diagnostics(&self, outcome: &StreamOutcome, warnings: u32) {
        let rows = if warnings > 0 {
            self.warning_rows()
        } else if matches!(outcome, StreamOutcome::Error(_)) {
            match self.session_rows("SHOW WARNINGS").await {
                Ok(rs) => diagnostics_rows(&rs),
                Err(_) => Vec::new(),
            }
        } else {
            return;
        };
        *self.cleared_diagnostics.lock() = rows;
    }

    /// Treats the session as lost, ended as `end` says. Returns `message`.
    fn set_aside(&self, message: String, end: session::SessionEnd) -> String {
        let (epoch, ()) = self.actor.current(|| ());
        let _ = self.actor.apply(session::Input::Ending { end, epoch });
        let _ = self.actor.apply(session::Input::LinkLost { in_flight: None, epoch });
        message
    }

    /// Jnana's own end of the session, when its driver can say why it gave
    /// the connection up.
    fn driver_cut(&self) -> Option<session::SessionEnd> {
        self.backend().cut_why().map(|why| session::SessionEnd::SetAside(Some(why)))
    }

    /// Set where the backend is opened or replaced.
    pub(crate) fn goes_by(&self, way: Option<crate::ssh::TunnelWay>) {
        *self.way.write() = way;
    }

    pub(crate) fn way(&self) -> Option<crate::ssh::TunnelWay> {
        self.way.read().clone()
    }

    /// Whether the tunnel this session goes by has closed. Another tunnel of
    /// the connection closing says nothing of it.
    pub(crate) fn tunnel_closed(&self) -> bool {
        self.way.read().as_ref().is_some_and(|w| w.is_closed())
    }

    /// The session's SSH tunnel is gone: an idle session on it is lost. One
    /// running a statement hears from that statement.
    pub(crate) fn lost_with_tunnel(&self) {
        if self.tunnel_closed() && self.actor.usable() && self.snapshot().running.is_none() {
            self.set_aside(String::new(), session::SessionEnd::TunnelClosed);
        }
    }

    /// Marks the session lost when its driver gave the connection up (a call
    /// cut part-way). Every call that would send on it asks first, so it is
    /// told of the loss, and of its transaction, with nothing sent.
    fn notice_cut(&self) {
        if self.actor.usable() && self.backend().is_cut() {
            let end = if self.tunnel_closed() {
                session::SessionEnd::TunnelClosed
            } else {
                self.driver_cut().unwrap_or(session::SessionEnd::Unknown)
            };
            self.set_aside(String::new(), end);
        }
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
        let more = more
            .into_iter()
            .map(|m| {
                let (outcome, error_kind) = match m {
                    stream::MoreResult::Rows(rs) => (Outcome::Rows(rs), None),
                    stream::MoreResult::Affected(n) => (Outcome::Affected(n), None),
                    stream::MoreResult::Error(e) => (Outcome::Error(e), Some(ErrorKind::Server)),
                    stream::MoreResult::Cancelled(e) => (Outcome::Error(e), Some(ErrorKind::Cancelled)),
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
    /// first error. The whole script passes the gate first. `budget` is each
    /// statement's room for long values.
    pub(crate) async fn stream_as(
        &self,
        source: gate::Source,
        script: &str,
        row_limit: usize,
        budget: crate::ResultBudget,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Gated<()> {
        let statements = sql::split_statements_in(script, self.engine(), self.server_settings());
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
                    let mut sink = stream::Sink::stream(row_limit, &tx, i).reading_output().holding(budget.clone());
                    let r = RUN_STATEMENT
                        .scope(i, self.exec(Stmt::from(&stmt), &mut sink, Origin::User, source, session::Purpose::Statement))
                        .await;
                    let failed =
                        matches!(r.outcome, StreamOutcome::Error(_) | StreamOutcome::Unknown(_)) || sink.more_error().is_some();
                    // Read by `exec` right after the statement, before the
                    // next one can raise its own; its Activity row has them.
                    let notices = sink.take_notices();
                    let summary = StreamSummary {
                        notices,
                        more: sink.take_more(),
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
        let statements = sql::split_statements_in(script, self.engine(), self.server_settings());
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
                    let (r, more) = RUN_STATEMENT.scope(i, self.run_stmt_all(Stmt::from(&stmt), row_limit, Origin::User, source)).await;
                    let failed = |r: &StatementResult| matches!(r.outcome, Outcome::Error(_) | Outcome::Unknown(_));
                    let stop = failed(&r) || more.iter().any(failed);
                    // Further result sets follow as results of their own.
                    results.push(r);
                    results.extend(more);
                    if stop {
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
        let Some(range) = sql::statement_at_in(src, cursor, self.engine(), self.server_settings()) else { return Gated::Ran(None) };
        let stmt = src[range.clone()].trim().to_string();
        let approved = match self.gated_run(gate::Source::Typed, std::slice::from_ref(&stmt), req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        let (result, more) =
            APPROVED.scope(approved, self.run_stmt_all(Stmt::from(&stmt), row_limit, Origin::User, gate::Source::Typed)).await;
        // Read with `take_more_results`.
        *self.more_results.lock() = more;
        Gated::Ran(Some((range, result)))
    }

    /// The server's plan for one statement, through the gate
    /// ([`gate::Source::Explain`]); logged as the user's statement, kept out
    /// of History. Oracle's `EXPLAIN PLAN` runs on the metadata lane (a
    /// `Now` job that is never shared).
    pub(crate) async fn explain(&self, sql_text: &str, analyze: bool, req: RunRequest) -> Result<Gated<Plan>> {
        let mut stmts = sql::split_statements_in(sql_text, self.engine(), self.server_settings());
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

    // -----------------------------------------------------------------------
    // Closing
    // -----------------------------------------------------------------------

    /// Whether this session is on its way out ([`Self::close`]).
    pub(crate) fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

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
        // What waits for a silent server (a Commit too) ends now, unsent.
        self.abort_outstanding();
        let lock = tokio::time::timeout(drain, self.run_lock.lock()).await.ok();
        // Its connection is going: nothing waits behind it any more.
        self.abort_outstanding();
        if lock.is_some()
            && self.actor.usable()
            && let Some(t) = self.snapshot().txn
        {
            // With an end: closing the socket below rolls back as well.
            let rollback = self.send_end(t.id, session::TxnEnd::Rollback(RollbackCause::SessionLost), Origin::Internal);
            let _ = tokio::time::timeout(limits::CLOSE_ROLLBACK.get(), rollback).await;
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

/// Said where the server didn't say, after an error, whether the transaction
/// with something of the person's in it is still open.
const OPEN_NOT_KNOWN: &str =
    "The server didn’t say whether the transaction is still open, so what is in it isn’t known: check before you rely on it.";

/// An agent's statement that needs the person's word (#282): the terminal
/// tells it by this.
pub const NEEDS_WORD: &str =
    "Not run: this needs the user’s word, as their changes are in the open transaction: it is theirs to commit or roll back.";

/// An agent's `BEGIN`, or a statement that sets how it runs, in a
/// transaction that isn't all its own.
const ALREADY_OPEN: &str =
    "Not run: a transaction is already open here, which isn’t yours alone. Go on in it as it is: don’t begin another, or set how it runs.";

/// An agent's savepoint statement that would move or take away one of the
/// person's.
const PERSONS_SAVEPOINT: &str =
    "Not run: the user has a savepoint in this transaction that this would move or take away. Give your savepoint another name.";

/// An agent's statement, when Jnana first finds a transaction already open as
/// it is about to send it.
const FOUND_OPEN: &str = "Not run: a transaction was already open here, which this statement didn't open, so it is the user's to commit or roll back. An agent runs nothing in it.";

/// The same of a CALL or compound statement, which may have written before it
/// failed.
const PROGRAM_ROLLED_BACK: &str = "Jnana's BEGIN for this statement was rolled back: it failed, and anything it had written there is undone.";

/// What became of the open transaction when its COMMIT failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommitVerdict {
    RolledBack,
    StillOpen,
    Unknown,
}

/// Whether `stmt` asks to commit: Jnana's own COMMIT of a transaction, or one
/// typed (`END` on PostgreSQL). Not a statement that commits by itself.
fn is_commit_of(stmt: &str, purpose: session::Purpose) -> bool {
    matches!(purpose, session::Purpose::End { end: session::TxnEnd::Commit, .. })
        || (purpose == session::Purpose::Statement
            && sql::leading_keywords(stmt, 1).first().is_some_and(|w| w == "COMMIT" || w == "END"))
}

/// What a failed COMMIT is told as: the server's words, after what became of
/// the changes.
fn commit_words(engine: Engine, verdict: CommitVerdict, error: &str) -> String {
    // Stopped by a cancel: Oracle ORA-01013, PostgreSQL 57014. (A stopped
    // MySQL COMMIT is never "rolled back": see `commit_verdict`.)
    let stopped = error.contains("ORA-01013")
        || (engine == Engine::Postgres && crate::DbError::parse(engine, error).sqlstate.as_deref() == Some("57014"));
    match verdict {
        CommitVerdict::Unknown => format!("{}\n{error}", crate::results::COMMIT_UNSURE),
        CommitVerdict::RolledBack if stopped => format!("{COMMIT_STOPPED}\n{error}"),
        CommitVerdict::RolledBack if engine == Engine::MySql => format!("The commit failed; the server rolled the changes back.\n{error}"),
        CommitVerdict::RolledBack | CommitVerdict::StillOpen => error.to_string(),
    }
}

/// The rows of a `SHOW WARNINGS`: level, code and message.
fn diagnostics_rows(rs: &crate::ResultSet) -> Vec<(String, String, String)> {
    (0..rs.row_count())
        .map(|i| {
            let cell = |c: usize| rs.cell(i, c).unwrap_or_default().to_string();
            (cell(0), cell(1), cell(2))
        })
        .collect()
}

/// The command tag PostgreSQL answers `stmt` with when it has ended the
/// transaction by committing it; `None` for a statement that doesn't.
fn committed_tag(stmt: &str) -> Option<&'static str> {
    let words = sql::leading_keywords(stmt, 2);
    match (words.first().map(String::as_str), words.get(1).map(String::as_str)) {
        (Some("COMMIT" | "END"), Some("PREPARED")) => None,
        (Some("COMMIT" | "END"), _) => Some("COMMIT"),
        (Some("PREPARE"), Some("TRANSACTION")) => Some("PREPARE TRANSACTION"),
        _ => None,
    }
}

/// Whether `outcome` is a MySQL or MariaDB parse error (1064): the server
/// executed nothing of the statement.
fn unparsed(engine: Engine, outcome: &StreamOutcome) -> bool {
    matches!(outcome, StreamOutcome::Error(e)
        if engine == Engine::MySql && crate::DbError::parse(engine, e).code.as_deref() == Some("1064"))
}

/// Said with a diagnostics statement after the end of Jnana's own transaction
/// emptied the server's list: what the server had listed, in its own words.
fn cleared_words(rows: &[(String, String, String)]) -> String {
    let listed = rows.iter().map(|(level, code, message)| format!("{level} {code}: {message}")).collect::<Vec<_>>().join("\n");
    format!("Jnana ended its own transaction after the statement before this, which can empty the server’s list. Before it, the server listed:\n{listed}")
}

/// Why a session whose wait a cancel ended was lost: by whose.
fn cancelled_end(run: Option<&Arc<crate::run::RunShared>>) -> session::SessionEnd {
    match run.and_then(|r| r.ended_by()) {
        Some(crate::CancelledBy::Agent(agent)) => session::SessionEnd::AgentStop(agent.to_string()),
        Some(crate::CancelledBy::Jnana) => session::SessionEnd::JnanaStop,
        Some(crate::CancelledBy::User) | None => session::SessionEnd::Stop,
    }
}

/// Said after an unknown COMMIT, whose connection is closed.
const CLOSED_AFTER_UNKNOWN: &str =
    "The connection was closed, so nothing the server still held of it can be committed later. The next statement runs on a new one.";
const CLOSED_AFTER_UNKNOWN_MANUAL: &str =
    "The connection was closed, so nothing the server still held of it can be committed later. Reconnect to go on.";

/// Whether `error` is MySQL or MariaDB stopping a statement: `KILL QUERY` or
/// a time limit.
fn stopped_statement(error: &str) -> bool {
    error.starts_with("ERROR 1317 ") || error.starts_with("ERROR 3024 ") || error.starts_with("ERROR 1969 ")
}

/// A statement that commits by itself, stopped or failed: what came before
/// it is saved.
fn committed_before_words(stopped: bool) -> String {
    let how = if stopped { "was stopped" } else { "failed" };
    format!("The earlier changes were committed when this statement began; the statement itself {how}.")
}

/// What became of the open changes of a transaction the server, asked after
/// an error, no longer has (or couldn't be asked about).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gone {
    Committed,
    /// No transaction, and nothing says whether it was saved.
    Unsure,
    /// The server didn't answer the question.
    Unanswered,
}

/// A COMMIT or ROLLBACK while what an earlier statement committed isn't known
/// ([`UserSession::settle_before_end`]), in words.
pub(super) enum UnsettledEnd {
    NotSent(String),
    /// Sent and accepted: it did what was asked, not to be told as failed.
    Taken(String),
    Unanswered(String),
}

/// Between the askings of [`UserSession::settle_before_end`].
const SETTLE_AGAIN: Duration = Duration::from_millis(200);

/// The transaction is gone after an error that doesn't say how.
const NONE_OPEN_UNSURE: &str = "The server says no transaction is open after this error: check what was saved.";

/// A COMMIT that was stopped and rolled back.
const COMMIT_STOPPED: &str = "The commit was stopped; the server rolled the changes back.";

/// A PostgreSQL COMMIT stopped while it waited for a synchronous standby.
const COMMITTED_UNREPLICATED: &str =
    "Committed, but the server stopped waiting for its standby: the changes may not be replicated there.";

/// How long the link check after a failed statement may take: a link that
/// doesn't answer within it is lost.
const PING_AFTER_FAILURE: Duration = Duration::from_secs(5);
/// How long after MariaDB's own statement limit Jnana's timer fires.
const MARIADB_TIMER_GRACE: Duration = Duration::from_secs(2);
/// For a `SLEEP` that `KILL QUERY` or the time limit cut short, which MySQL
/// answers as finished, with no error.
const SLEEP_CANCELLED: &str = "Cancelled. The server answered as if the statement had finished, so no result is shown.";
const SLEEP_TIMED_OUT: &str = "Stopped by the statement timeout. The server answered as if the statement had finished, so no result is shown.";

/// A statement whose cancel could not reach the server: the wait was
/// stopped and the session's connection closed. Its outcome is unknown.
pub(crate) fn cancel_unreached_message(name: &str) -> String {
    format!(
        "No longer waiting: the cancel couldn’t reach {name}, so the connection was closed. \
         The statement may or may not have run; check before you run it again."
    )
}

/// Added where the wait for a statement is given up with a change open.
const CHANGES_GONE: &str = " Uncommitted changes are gone.";

/// Said of a statement that commits by itself, whose connection closes.
const MAY_STILL_RUN: &str = "It may still run, and it commits by itself: check before you run it again.";

/// The same, with a change open that it commits with its own.
const MAY_STILL_RUN_SAVING: &str = "It may still run, and it commits by itself, your open changes with it: check before you run it again.";

fn may_still_run(saves: bool) -> &'static str {
    if saves { MAY_STILL_RUN_SAVING } else { MAY_STILL_RUN }
}

/// What the end of a given-up wait says: `message`, with what became of an
/// open change. A statement that commits by itself may still be running:
/// that is said in place of "may or may not have run". `commits_sent`: it
/// commits the `open` change.
fn closed_over(message: String, commits_itself: bool, commits_sent: bool, open: bool) -> String {
    match (commits_itself, message.split_once(" The statement may or may not")) {
        (true, Some((closed, _))) => format!("{closed} {}", may_still_run(commits_sent && open)),
        _ if open && !commits_sent => format!("{message}{CHANGES_GONE}"),
        _ => message,
    }
}

/// Why neither Jnana nor an agent stops a statement only closing would stop.
fn only_closing_stops(commits_itself: bool, saves: bool) -> String {
    let why = "Jnana can’t stop this statement without closing the connection";
    match commits_itself {
        true => format!("{why}. {}", may_still_run(saves)),
        false => format!("{why}, which would undo your open change."),
    }
}

/// What a statement still running past its time limit is said to be.
enum PastLimit<'a> {
    /// Left running: closing its connection would undo a change that was
    /// open before it.
    Kept,
    /// The cancel didn't go (the reason), and is tried again.
    Retrying(&'a str),
    /// The server took the cancel and the statement still runs.
    Asked,
}

impl PastLimit<'_> {
    /// `runs_on`: the statement commits by itself. `saves`: and the open
    /// change with it.
    fn words(&self, limit: Duration, runs_on: bool, saves: bool) -> String {
        let t = if limit.subsec_millis() == 0 { format!("{} s", limit.as_secs()) } else { format!("{:.1} s", limit.as_secs_f64()) };
        let then = match self {
            PastLimit::Kept => only_closing_stops(runs_on, saves),
            // A Stop can't reach the server either: it closes at once.
            PastLimit::Retrying(why) => {
                let after = if runs_on { format!(" {}", may_still_run(saves)) } else { String::new() };
                format!(
                    "Jnana couldn’t stop this statement yet and is trying again ({}). Stopping it now closes the connection.{after}",
                    why.trim_end_matches('.')
                )
            }
            PastLimit::Asked => "Jnana asked the server to stop this statement, and it is still running.".to_string(),
        };
        format!("The time limit of {t} has passed. {then}")
    }
}

/// The wait for a statement ended because nothing can tell the server to
/// stop it. `open`: a transaction was open before it; `writes`: the statement
/// itself could write.
/// `commits_itself`: the statement commits as it runs (DDL on MySQL and
/// Oracle), and the server may still be at it.
fn cannot_stop_message(why: Option<&CancelUnavailable>, commits: bool, commits_itself: bool, open: bool, writes: bool) -> String {
    // A statement that commits by itself is `commits` too with a transaction
    // open: it is asked about first, nobody having typed a COMMIT.
    let closed = if commits_itself {
        if commits {
            "The connection was closed. It may still run, and it commits by itself, your open changes with it: check before you run it again."
        } else {
            "The connection was closed. It may still run, and it commits by itself: check before you run it again."
        }
    } else if commits {
        "The connection was closed. Whether the COMMIT went through is unknown."
    } else if open {
        "The connection was closed. Changes not yet committed are undone."
    } else if writes {
        "The connection was closed. What this statement changed and had not committed is undone."
    } else {
        "The connection was closed."
    };
    let why = why.map(control::cannot).unwrap_or_default();
    format!("{why} {closed}")
}

/// A statement whose cancel went and brought no end to it, and the user
/// stopped waiting. Its outcome is unknown. `by_break`: Oracle's break, of
/// which nothing says that it arrived; else the server took the cancel.
fn cancel_unanswered_message(name: &str, by_break: bool) -> String {
    let what = match by_break {
        true => format!("{name} didn’t answer the cancel"),
        false => format!("{name} took the cancel and the statement didn’t answer"),
    };
    format!("No longer waiting: {what}, so the connection was closed. The statement may or may not have run; check before you run it again.")
}

/// Whether `stmt` only closes what Jnana's own guard opened: the ROLLBACK or
/// (MySQL) COMMIT after a guarded read, or the ROLLBACK of a BEGIN whose write
/// failed. It goes
/// out even when the run's handle was dropped, else the session would stay
/// in that transaction.
fn closes_guard(purpose: session::Purpose, stmt: &str) -> bool {
    match purpose {
        session::Purpose::Guard => matches!(sql::first_keyword(stmt).as_str(), "ROLLBACK" | "COMMIT"),
        // Whoever the edits' rollback is for (`edit_txn::undo_all`).
        session::Purpose::End { end, .. } => matches!(end, session::TxnEnd::Rollback(RollbackCause::Failed | RollbackCause::User | RollbackCause::Agent)),
        // A stopped read still leaves the edit transaction usable.
        session::Purpose::Statement => stmt == UNDO_READ,
    }
}

/// Whether the statement's own words end no transaction.
fn step_ends_nothing(step: session::TxnStep) -> bool {
    matches!(step, session::TxnStep::None | session::TxnStep::Opens)
}

/// The savepoint a read in the grid's edit transaction runs behind.
const SET_READ_POINT: &str = "SAVEPOINT jnana_read";
const UNDO_READ: &str = "ROLLBACK TO SAVEPOINT jnana_read";
const KEEP_READ: &str = "RELEASE SAVEPOINT jnana_read";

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
