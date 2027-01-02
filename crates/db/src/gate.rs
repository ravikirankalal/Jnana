//! The policy gate: every statement whose text comes from the user passes
//! here before anything is sent.
//!
//! - [`evaluate`] is pure. It reads the profile's [`Mode`], the app's
//!   [`GatePrefs`], the session's [`GateState`] and where the text came from
//!   ([`Source`]), and answers for the whole run: [`Verdict::Allow`],
//!   [`Verdict::Confirm`] with the reasons to ask about, or
//!   [`Verdict::Refuse`].
//! - [`guard`] is pure too: how `exec` wraps one statement on a
//!   confirm-commits connection ([`Guard`]).
//! - The UI never decides; it shows the reasons and resubmits with the
//!   [`ConfirmToken`] it was given ([`crate::Connection::run_streaming`]).

use std::fmt;

use parking_lot::Mutex;

use crate::session::{Epoch, TxnId};
use crate::sql::{self, TokenKind};
use crate::{ConnectionProfile, Engine, Environment, StatementClass, plan, safety};

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// What the profile asks for (pure data from [`ConnectionProfile`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub read_only: bool,
    /// [`ConnectionProfile::confirms_commits`]: true for every connection.
    pub confirm_commits: bool,
    pub production: bool,
}

impl Mode {
    pub fn of(p: &ConnectionProfile) -> Self {
        Self {
            read_only: p.read_only,
            confirm_commits: p.confirms_commits(),
            production: p.environment == Some(Environment::Production),
        }
    }
}

/// App-level preferences the gate applies (process-wide, set by the shell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatePrefs {
    /// Ask before an UPDATE or DELETE without a WHERE clause.
    pub confirm_unbounded_writes: bool,
}

impl Default for GatePrefs {
    fn default() -> Self {
        Self { confirm_unbounded_writes: crate::Preferences::default().confirm_unbounded_writes }
    }
}

static PREFS: Mutex<Option<GatePrefs>> = Mutex::new(None);

/// Sets the preferences the gate applies from now on (at startup and on
/// every change of the app's preferences).
pub fn set_prefs(p: GatePrefs) {
    *PREFS.lock() = Some(p);
}

/// The preferences the gate applies; the defaults until [`set_prefs`].
pub fn prefs() -> GatePrefs {
    PREFS.lock().unwrap_or_default()
}

/// Where the text came from. Logging keeps using [`crate::Origin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// The editor: run, run statement, run script, Run again.
    Typed,
    /// Jnana SQL built from user input: table query, paging, the COUNT(*)
    /// wrap, grid edits, schema switch, replay of user settings.
    Generated,
    Explain { analyze: bool },
    /// The profile's session SQL at connect and reconnect.
    Setup,
    /// Fixed Jnana SQL only (guards, schema reads, ping): never gated.
    Internal,
}

/// The session as the gate sees it (pure data from the session core).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateState {
    pub epoch: Epoch,
    pub txn: Option<TxnId>,
    /// The open transaction's writes: (statements counted, writes the
    /// server holds that were not counted). `None` when none is open. A
    /// statement that commits by itself asks first while one is open, as
    /// it would commit them ([`implicit_commit_question`]).
    pub open: Option<(usize, bool)>,
    /// How the server reads the session's text, when it has said.
    pub settings: Option<crate::sql::ServerSettings>,
}

impl GateState {
    /// No transaction open.
    pub fn idle(epoch: Epoch) -> Self {
        GateState { epoch, txn: None, open: None, settings: None }
    }
}

/// The question for [`Reason::ImplicitCommit`]: `verb` commits by itself;
/// `open`: the open transaction's writes as [`GateState::open`] has them.
/// "ALTER TABLE commits by itself: it would commit the open transaction (2
/// writes) first." / "(writes not counted)". `None` with no transaction
/// open (the client's own copy then: "commits at once on X").
pub fn implicit_commit_question(verb: &str, open: Option<(usize, bool)>) -> Option<String> {
    let (writes, uncounted) = open?;
    let what = writes_words(writes, uncounted);
    if stops_server(verb) {
        return Some(format!("{verb} stops the server: the open transaction ({what}) is lost."));
    }
    if leaves_transaction_open(verb) {
        let unless = if verb == "KILL" { ", unless this kills your own connection" } else { "" };
        return Some(format!("{verb} {} and can’t be rolled back; the open transaction stays open{unless}.", at_once_words(verb)));
    }
    Some(format!("{verb} commits by itself: it would commit the open transaction ({what}) first."))
}

/// Whether `verb` (of [`takes_effect_at_once`]) commits as it runs. Nothing
/// of PostgreSQL's does: its `VACUUM` and the like run outside a transaction.
pub fn commits_when_run(verb: &str, engine: Engine) -> bool {
    engine != Engine::Postgres && !leaves_transaction_open(verb)
}

/// The open transaction's writes, in words.
pub fn writes_words(writes: usize, uncounted: bool) -> String {
    if uncounted { "writes not counted".to_string() } else { format!("{writes} write{}", if writes == 1 { "" } else { "s" }) }
}

/// Whether `verb` stops the server, and an open transaction with it.
pub fn stops_server(verb: &str) -> bool {
    matches!(verb, "SHUTDOWN" | "RESTART")
}

/// What is said `verb`, one that leaves the transaction open, does: a
/// setting kept for a restart may not take effect now.
pub fn at_once_words(verb: &str) -> &'static str {
    if verb == "ALTER SYSTEM" || verb.ends_with("PERSIST") { "is saved at once" } else { "takes effect at once" }
}

// ---------------------------------------------------------------------------
// Verdicts
// ---------------------------------------------------------------------------

/// Something to confirm before the run, in this order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Reason {
    /// UPDATE / DELETE without a top-level WHERE; only when the preference
    /// asks for it, and only for typed SQL.
    UnboundedWrite { verb: String, table: Option<String> },
    /// A statement that takes effect at once ([`takes_effect_at_once`]) on a
    /// confirm-commits connection.
    ImplicitCommit { verb: String, engine: Engine },
    /// EXPLAIN ANALYZE of a statement that is not a plain read: it runs it.
    AnalyzeRuns { verb: String },
}

impl Reason {
    /// The kind, for de-duplication, ordering and the audit line.
    pub fn kind(&self) -> &'static str {
        match self {
            Reason::UnboundedWrite { .. } => "unbounded write",
            Reason::ImplicitCommit { .. } => "implicit commit",
            Reason::AnalyzeRuns { .. } => "analyze runs",
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Reason::UnboundedWrite { .. } => 0,
            Reason::ImplicitCommit { .. } => 1,
            Reason::AnalyzeRuns { .. } => 2,
        }
    }
}

/// Why a run is refused (nothing of it is sent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefuseReason {
    /// PostgreSQL's `COPY … FROM STDIN` or `TO STDOUT`, which needs a
    /// protocol Jnana doesn't speak: the server would wait for data.
    CopyProtocol,
    /// A write or DDL on a read-only connection.
    ReadOnly,
    /// It would turn the server's read-only mode off (read-only connection).
    ReadOnlySwitch,
    /// It would turn autocommit on (MySQL confirm-commits connection).
    AutocommitSwitch,
    /// EXPLAIN ANALYZE of a write outside a transaction, without confirm-commits.
    AnalyzeNeedsTxn,
    /// EXPLAIN ANALYZE on Oracle.
    AnalyzeUnavailable,
    /// A PostgreSQL statement that cannot run in a transaction block, while
    /// one is open.
    OutsideTransaction { verb: String },
    /// The run continues a session that a reconnect has since replaced.
    SessionReplaced { expected: Epoch, current: Epoch },
    /// The session is lost and the profile reconnects only when asked.
    SessionLost,
    /// The transaction the run builds on ([`RunRequest::needs_txn`]) is no
    /// longer open and did not commit.
    TxnGone,
    /// A read-only agent's run while the user's transaction is open in the
    /// same terminal (phase 9): the agent waits.
    AgentWaits,
}

/// A refused run: the statement that was refused and the message to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub reason: RefuseReason,
    pub statement: String,
    pub message: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refusal {}

/// How `exec` wraps one statement (pure; recomputed per statement at exec time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// Run as is: already in a transaction, a session or transaction
    /// statement, or not a confirm-commits connection.
    None,
    /// PostgreSQL `BEGIN READ ONLY` / MySQL `START TRANSACTION READ ONLY`,
    /// the statement, then `ROLLBACK` (decision D1).
    ReadTxn,
    /// PostgreSQL `BEGIN` / MySQL `START TRANSACTION`: the transaction
    /// waits for Commit (`TxnOrigin::Confirming`).
    Begin,
    /// Nothing before the statement and `ROLLBACK` after it: a MySQL read
    /// that calls nothing that could write ([`guard`]); autocommit is off.
    EndRead,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// The pure form; the connection turns it into a [`Confirmation`].
    Confirm(Vec<Reason>),
    Refuse(Refusal),
}

/// Proof that the user answered the gate's questions for one run. Not
/// `Clone` or `Copy`: it is consumed when presented, valid or not.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfirmToken(pub(crate) u64);

#[cfg(feature = "test-support")]
impl ConfirmToken {
    /// A token for tests (a simulated run's `Gated::NeedsConfirmation`).
    /// It is not in any connection's book, so presenting it to a real
    /// connection is refused like any unknown token.
    pub fn for_test(n: u64) -> Self {
        ConfirmToken(n)
    }
}

#[cfg(feature = "test-support")]
impl<T> Gated<T> {
    /// A simulated run that stops at Jnana's question: `reasons` with a
    /// test token (for a terminal's `Simulated` answer).
    pub fn confirm_for_test(reasons: Vec<Reason>, token: u64) -> Self {
        Gated::NeedsConfirmation(Confirmation { reasons, token: ConfirmToken::for_test(token) })
    }
}

/// What the UI asks about, and the token to resubmit with once every reason
/// is answered.
#[derive(Debug, PartialEq, Eq)]
pub struct Confirmation {
    pub reasons: Vec<Reason>,
    pub token: ConfirmToken,
}

/// The outcome of a gated run.
#[derive(Debug)]
pub enum Gated<T> {
    Ran(T),
    NeedsConfirmation(Confirmation),
    Refused(Refusal),
}

impl<T> Gated<T> {
    /// The result, when it ran.
    pub fn ran(self) -> Option<T> {
        match self {
            Gated::Ran(t) => Some(t),
            _ => None,
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Gated<U> {
        match self {
            Gated::Ran(t) => Gated::Ran(f(t)),
            Gated::NeedsConfirmation(c) => Gated::NeedsConfirmation(c),
            Gated::Refused(r) => Gated::Refused(r),
        }
    }
}

/// What a caller passes with a gated run.
#[derive(Debug, Default)]
pub struct RunRequest {
    /// The token of an answered [`Confirmation`] for this exact run.
    pub token: Option<ConfirmToken>,
    /// The session the caller saw (when it continues a transaction it saw
    /// open): a run on a newer session is refused with
    /// [`RefuseReason::SessionReplaced`].
    pub expect_epoch: Option<Epoch>,
    /// The transaction the caller saw open with `expect_epoch`, named in
    /// the refusal.
    pub expect_txn: Option<TxnId>,
    /// An agent's write or COMMIT that builds on its own uncommitted writes:
    /// sent only while that transaction is still open, or committed, as the
    /// session takes the run. Otherwise refused with
    /// [`RefuseReason::TxnGone`]. `None` (every run of the user's): nothing
    /// is expected.
    pub needs_txn: Option<TxnId>,
    /// The script file the run comes from (its tab's file), kept with each
    /// statement in History so it can be opened there again.
    pub source_file: Option<std::path::PathBuf>,
    /// Where the run comes from (file, scratch, query tab, terminal or
    /// palette), kept with each statement in History. `None`: a file when
    /// `source_file` is set, else unknown.
    pub source: Option<crate::history::RunSource>,
    /// The statements' query names (phase 12), by their place in the
    /// script as sent (split order): History and Activity keep each with
    /// its statement. The recorded SQL never holds the `-- jnana:` line.
    pub names: Vec<RunName>,
    /// The agent this run is for, when an agent's step runs on a session
    /// that is not its own (a query or table tab, phase 17i): stamped on
    /// the run's Activity and History rows in place of the session's own
    /// agent tag (name, reason, registered name, code run and step).
    /// `None`: the session's tag, if any, as before.
    pub agent: Option<crate::AgentNote>,
    /// The tab the run is started from: an opaque tag the UI chooses,
    /// stamped on every Activity row the run logs
    /// ([`crate::ActivityEntry::tab`]). `None`: untagged.
    pub tab: Option<u64>,
}

/// A statement's name for History (phase 12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunName {
    /// 0-based, in split order of the script sent.
    pub statement: usize,
    pub name: String,
    pub by: crate::history::NamedBy,
    /// The name this run replaced (Jnana renamed it).
    pub was: Option<String>,
    /// The reason an agent gave for running it (its MCP `reason`); `None`
    /// for the user's own runs. Kept with the run in History.
    pub reason: Option<String>,
}

impl RunRequest {
    pub fn with_token(token: Option<ConfirmToken>) -> Self {
        Self { token, ..Self::default() }
    }

    /// The source History records for this run.
    pub fn run_source(&self) -> crate::history::RunSource {
        match (&self.source, &self.source_file) {
            (Some(s), _) => s.clone(),
            (None, Some(f)) => crate::history::RunSource::File(f.clone()),
            (None, None) => crate::history::RunSource::Unknown,
        }
    }
}

// ---------------------------------------------------------------------------
// Copy
// ---------------------------------------------------------------------------

/// "{name} is read-only. This statement would turn read-only mode off, so it was not run." (D7)
pub fn read_only_switch_message(name: &str) -> String {
    format!("{name} is read-only. This statement would turn read-only mode off, so it was not run.")
}

/// "In Jnana every edit waits for COMMIT. This statement would turn
/// autocommit on for {name}, so it was not run." (D7)
pub fn autocommit_switch_message(name: &str) -> String {
    format!("In Jnana every edit waits for COMMIT. This statement would turn autocommit on for {name}, so it was not run.")
}

/// The refusal of a statement that cannot run in a transaction block while
/// one is open.
pub fn outside_transaction_message(name: &str, verb: &str) -> String {
    format!("{verb} can’t run inside a transaction, and one is open on {name}. COMMIT or ROLLBACK first, then run it.")
}

/// EXPLAIN ANALYZE of a write outside a transaction (today's copy).
pub const ANALYZE_NEEDS_TXN: &str = "EXPLAIN ANALYZE runs the statement, and this one may change data. Run BEGIN first \
     (and ROLLBACK afterwards) to analyze it inside a transaction.";

/// EXPLAIN ANALYZE on Oracle (today's copy).
pub const ANALYZE_UNAVAILABLE: &str = "EXPLAIN ANALYZE is not available for Oracle: measured plans need \
     V$SQL_PLAN_STATISTICS_ALL access. The estimated plan works without it.";

/// Added to the server's error when a read Jnana ran in a read-only
/// transaction tried to write.
pub const READ_ONLY_READ_HINT: &str = "Jnana ran this read in a read-only transaction. To let it write, run BEGIN first, \
     then run it again: it waits for COMMIT.";

/// Adds [`READ_ONLY_READ_HINT`] to `error` if it is the server's refusal of a
/// write in a read-only transaction (PostgreSQL 25006, MySQL 1792).
pub(crate) fn explain_read_only_refusal(error: &mut String) {
    if error.starts_with("ERROR 25006:") || error.starts_with("ERROR 1792 ") {
        error.push('\n');
        error.push_str(READ_ONLY_READ_HINT);
    }
}

/// A run that continued a transaction of a session since lost or replaced
/// (approved copy, mockup "Refusals"). Without the transaction's number:
/// the run was asked for on the old session.
pub fn session_replaced_message(name: &str, txn: Option<TxnId>) -> String {
    match txn {
        Some(t) => format!("Not run. Transaction {t} ended when {name} lost its session, and this statement belonged to it."),
        None => format!("Not run. {name} lost its session since this run was asked for."),
    }
}

/// A read-only agent's run while the user's transaction is open (phase 9).
pub const AGENT_WAITS: &str = "You have a transaction open in this terminal. Commit or roll it back first; the agent waits until then.";

/// A run on a lost session of a manual-reconnect profile (approved, mockup 3.0d).
pub fn session_lost_message(name: &str) -> String {
    format!("{name} lost its session. Reconnect to continue.")
}

const TXN_GONE: &str = "The transaction your earlier changes were in is no longer open, so this was not sent.";

fn refusal(reason: RefuseReason, statement: &str, name: &str) -> Refusal {
    let message = match &reason {
        RefuseReason::CopyProtocol => {
            "COPY … FROM STDIN and TO STDOUT need psql's copy protocol, which Jnana doesn't use. Use \\copy in a terminal instead: \\copy t from 'data.csv' csv header".to_string()
        }
        RefuseReason::ReadOnly => safety::read_only_message(name),
        RefuseReason::ReadOnlySwitch => read_only_switch_message(name),
        RefuseReason::AutocommitSwitch => autocommit_switch_message(name),
        RefuseReason::AnalyzeNeedsTxn => ANALYZE_NEEDS_TXN.to_string(),
        RefuseReason::AnalyzeUnavailable => ANALYZE_UNAVAILABLE.to_string(),
        RefuseReason::OutsideTransaction { verb } => outside_transaction_message(name, verb),
        RefuseReason::SessionReplaced { .. } => session_replaced_message(name, None),
        RefuseReason::SessionLost => session_lost_message(name),
        RefuseReason::TxnGone => TXN_GONE.to_string(),
        RefuseReason::AgentWaits => AGENT_WAITS.to_string(),
    };
    Refusal { reason, statement: statement.to_string(), message }
}

/// A refusal of `statement` for `reason`, with its copy (for the session
/// checks the connection makes before the gate: epoch, manual reconnect).
pub fn refuse(reason: RefuseReason, statement: &str, name: &str) -> Refusal {
    refusal(reason, statement, name)
}

/// Whether a run that builds on transaction `needs`
/// ([`RunRequest::needs_txn`]) is refused: that one is neither open in
/// `state` nor `committed`.
pub fn txn_gone(needs: Option<TxnId>, state: &GateState, committed: impl FnOnce(TxnId) -> bool) -> bool {
    needs.is_some_and(|txn| state.txn != Some(txn) && !committed(txn))
}

// ---------------------------------------------------------------------------
// The gate
// ---------------------------------------------------------------------------

/// The pure gate: the whole run, before anything is sent. Folds the
/// transaction state through the statements, so `BEGIN; ALTER …` on MySQL is
/// seen as it will run.
///
/// 1. Refusals over the whole script: the first one wins, and nothing runs.
/// 2. Then every reason over the whole script, one per kind, in the order
///    of [`Reason`].
pub fn evaluate(
    mode: Mode,
    engine: Engine,
    prefs: GatePrefs,
    state: GateState,
    source: Source,
    statements: &[String],
    connection_name: &str,
) -> Verdict {
    if source == Source::Internal {
        return Verdict::Allow;
    }
    let adds_begin = mode.confirm_commits && !mode.read_only;
    let mut in_txn = state.txn.is_some();
    // The open one is still the one that was open before the script.
    let mut sessions = in_txn;
    for (i, stmt) in statements.iter().enumerate() {
        if let Some(mut r) = refusal_for(mode, engine, source, in_txn, stmt, connection_name) {
            // The script itself opens the one in the way.
            if !sessions
                && let RefuseReason::OutsideTransaction { verb } = &r.reason
            {
                r.message = format!(
                    "{verb} can’t run inside a transaction, and the statements before it open one on {connection_name}. Put a COMMIT before it, or run it on its own."
                );
            }
            return Verdict::Refuse(r);
        }
        // Nothing follows the last one to be judged by it: a single
        // statement is not parsed again for that.
        if i + 1 < statements.len() {
            in_txn = fold(in_txn, stmt, engine, adds_begin);
            sessions = sessions && in_txn && !ends_txn(stmt, engine);
        }
    }
    let mut reasons: Vec<Reason> = Vec::new();
    let mut add = |r: Reason| {
        let Some(held) = reasons.iter_mut().find(|x| x.kind() == r.kind()) else {
            return reasons.push(r);
        };
        // One question a kind, of the most serious: a statement that commits
        // is never hidden behind an earlier one that leaves the transaction
        // open (SET GLOBAL, KILL), and nor is one that stops the server.
        if matches!(held, Reason::ImplicitCommit { verb, .. } if leaves_transaction_open(verb) && !stops_server(verb))
            && matches!(&r, Reason::ImplicitCommit { verb, .. } if !leaves_transaction_open(verb) || stops_server(verb))
        {
            *held = r;
        }
    };
    // Whether a transaction is open before each statement (folded through
    // the script, as for the refusals).
    let mut open_before = state.txn.is_some();
    for (i, stmt) in statements.iter().enumerate() {
        if source == Source::Typed
            && prefs.confirm_unbounded_writes
            && let Some((verb, table)) = unbounded_write_in(stmt, engine, state.settings)
        {
            add(Reason::UnboundedWrite { verb, table });
        }
        // It takes effect at once: asked on a confirm-commits connection,
        // and on any connection while a transaction is open (it would commit
        // that transaction's writes too).
        if (mode.confirm_commits || open_before)
            && matches!(source, Source::Typed | Source::Generated)
            // Inside a transaction, what PostgreSQL lets run there
            // ([`refused_in_txn`]) waits for its COMMIT like any write.
            && !(open_before && safety::outside_transaction_verb(stmt, engine).is_some())
            && let Some(verb) = takes_effect_at_once(stmt, engine)
        {
            add(Reason::ImplicitCommit { verb, engine });
        }
        if i + 1 < statements.len() {
            open_before = fold(open_before, stmt, engine, adds_begin);
        }
        if source == (Source::Explain { analyze: true }) && !plan::is_read_only(stmt, engine) {
            add(Reason::AnalyzeRuns { verb: verb_of(stmt) });
        }
    }
    reasons.sort_by_key(Reason::rank);
    if reasons.is_empty() { Verdict::Allow } else { Verdict::Confirm(reasons) }
}

/// Said in a terminal of a `COPY` that would need psql's copy protocol.
pub(crate) const COPY_PROTOCOL: &str = "COPY … FROM STDIN and TO STDOUT need psql's copy protocol, which this terminal doesn't use.";

/// Whether `stmt` is a `COPY … FROM STDIN` or `COPY … TO STDOUT`, by the
/// statement's own words: not those in brackets, quotes or comments.
pub(crate) fn needs_copy_protocol(stmt: &str) -> bool {
    use crate::sql::TokenKind::{Function, Ident, Keyword, Operator, Punct, Type};
    let rules = Engine::Postgres.dialect().lex_rules();
    let mut depth = 0i32;
    let mut words = Vec::new();
    for t in crate::sql::lex(stmt, rules) {
        let text = &stmt[t.start..t.end];
        match t.kind {
            Punct | Operator => {
                depth += text.matches('(').count() as i32 - text.matches(')').count() as i32;
            }
            Keyword | Ident | Type | Function if depth == 0 => words.push(text.to_ascii_uppercase()),
            _ => {}
        }
    }
    words.first().is_some_and(|w| w == "COPY")
        && words.windows(2).any(|w| matches!((w[0].as_str(), w[1].as_str()), ("FROM", "STDIN") | ("TO", "STDOUT")))
}

/// Below PostgreSQL 12 `ALTER TYPE … ADD VALUE` is refused inside a
/// transaction, one the script opens included ([`evaluate`] leaves it to the
/// server, not knowing its version).
pub fn refused_below_postgres_12(mode: Mode, state: GateState, source: Source, statements: &[String], connection_name: &str) -> Option<Refusal> {
    if !matches!(source, Source::Typed | Source::Generated) {
        return None;
    }
    let adds_begin = mode.confirm_commits && !mode.read_only;
    let mut in_txn = state.txn.is_some();
    for stmt in statements {
        if in_txn
            && let Some(verb) = safety::outside_transaction_verb(stmt, Engine::Postgres).filter(|verb| verb.starts_with("ALTER TYPE"))
        {
            return Some(refusal(RefuseReason::OutsideTransaction { verb }, stmt, connection_name));
        }
        in_txn = fold(in_txn, stmt, Engine::Postgres, adds_begin);
    }
    None
}

/// The refusal for one statement now, if any (also re-checked by `exec`
/// right before the statement is sent, as defence in depth).
pub fn refusal_for(
    mode: Mode,
    engine: Engine,
    source: Source,
    in_txn: bool,
    stmt: &str,
    connection_name: &str,
) -> Option<Refusal> {
    if source == Source::Internal {
        return None;
    }
    let refuse = |reason| Some(refusal(reason, stmt, connection_name));
    if engine == Engine::Postgres && needs_copy_protocol(stmt) {
        return refuse(RefuseReason::CopyProtocol);
    }
    let class = safety::classify(stmt, engine);
    if mode.read_only {
        let writes = match source {
            Source::Typed | Source::Generated | Source::Explain { analyze: true } => class.writes(),
            // The EXPLAIN of a write only plans it; analyze is above.
            Source::Explain { analyze: false } | Source::Setup | Source::Internal => false,
        };
        // A write that turns read-only off (`DISCARD ALL`) is a switch first.
        if switches_read_only_off(stmt, engine) {
            return refuse(RefuseReason::ReadOnlySwitch);
        }
        if writes {
            return refuse(RefuseReason::ReadOnly);
        }
    }
    if mode.confirm_commits && switches_autocommit_on(stmt, engine) {
        return refuse(RefuseReason::AutocommitSwitch);
    }
    if let Source::Explain { analyze: true } = source {
        if !engine.capabilities().explain_analyze {
            return refuse(RefuseReason::AnalyzeUnavailable);
        }
        if !plan::is_read_only(stmt, engine) && !in_txn && !mode.confirm_commits {
            return refuse(RefuseReason::AnalyzeNeedsTxn);
        }
    }
    // Outside a transaction it is asked about ([`evaluate`]) and sent as it
    // is ([`guard`]).
    if in_txn
        && matches!(source, Source::Typed | Source::Generated)
        && let Some(verb) = refused_in_txn(stmt, engine)
    {
        return refuse(RefuseReason::OutsideTransaction { verb });
    }
    None
}

/// The verb of a statement that takes effect as soon as it runs and can't
/// be rolled back: DDL and `LOCK TABLES` on MySQL and Oracle, and a
/// PostgreSQL statement that cannot run in a transaction block (`VACUUM`,
/// `CREATE INDEX CONCURRENTLY`, `CREATE DATABASE`…).
pub fn takes_effect_at_once(stmt: &str, engine: Engine) -> Option<String> {
    if safety::implicit_commit(stmt, engine) {
        let run = match engine {
            Engine::MySql => crate::engine::mysql::dialect::run_by(stmt).unwrap_or(stmt),
            _ => stmt,
        };
        Some(implicit_commit_verb(run))
    } else {
        safety::outside_transaction_verb(stmt, engine).or_else(|| engine.dialect().at_once_verb(stmt))
    }
}

/// Whether `verb` (of [`takes_effect_at_once`]) takes effect with no
/// transaction of its own and commits none: the words say "takes effect at
/// once", not that it commits.
pub fn leaves_transaction_open(verb: &str) -> bool {
    matches!(verb, "SET GLOBAL" | "SET PERSIST" | "RESET PERSIST" | "KILL" | "SHUTDOWN" | "RESTART" | "PURGE BINARY LOGS" | "ALTER SYSTEM")
}

/// The open transaction's writes (as [`GateState::open`]) after `stmt`, from
/// before it: [`evaluate`]'s own fold, for words about a script.
/// `confirm_commits`: the connection's ([`Mode::confirm_commits`]), with
/// which Jnana's own BEGIN opens one before a write.
pub fn open_after(open: Option<(usize, bool)>, stmt: &str, engine: Engine, confirm_commits: bool) -> Option<(usize, bool)> {
    use crate::session::TxnStep;
    let step = TxnStep::of(stmt, engine);
    let (writes, uncounted) = match step {
        TxnStep::Commits | TxnStep::CommitsAndOpens | TxnStep::RollsBackAndOpens => (0, false),
        _ => open.unwrap_or((0, false)),
    };
    // What takes effect at once is no write of the transaction's.
    let wrote = matches!(step, TxnStep::Opens | TxnStep::None) && safety::is_write(stmt, engine) && engine.dialect().at_once_verb(stmt).is_none();
    fold(open.is_some(), stmt, engine, confirm_commits).then(|| (writes + usize::from(wrote), uncounted))
}

/// The open transaction as it will be when the statement the question names
/// (`verb`, of [`takes_effect_at_once`]) runs.
pub fn open_when_asked(open: Option<(usize, bool)>, statements: &[String], engine: Engine, confirm_commits: bool, verb: &str) -> Option<(usize, bool)> {
    let before = statements.iter().take_while(|stmt| takes_effect_at_once(stmt, engine).as_deref() != Some(verb));
    before.fold(open, |open, stmt| open_after(open, stmt, engine, confirm_commits))
}

/// The statement's verb where the server refuses it inside a transaction.
/// `ALTER TYPE … ADD VALUE` is left to the server: from PostgreSQL 12 it
/// runs there, and the version isn't known here.
pub fn refused_in_txn(stmt: &str, engine: Engine) -> Option<String> {
    safety::outside_transaction_verb(stmt, engine).filter(|verb| !verb.starts_with("ALTER TYPE"))
}

/// Whether `stmt` ends the transaction open before it, though it may open
/// another.
pub fn ends_txn(stmt: &str, engine: Engine) -> bool {
    use crate::session::TxnStep;
    matches!(TxnStep::of(stmt, engine), TxnStep::Commits | TxnStep::CommitsAndOpens | TxnStep::RollsBack | TxnStep::RollsBackAndOpens)
        || prepares(stmt, engine)
}

/// Whether `stmt` would end the transaction open before it or take part of
/// it back: what an agent never sends into one that isn't its own. Besides
/// [`ends_txn`]: `ROLLBACK TO [SAVEPOINT]`, and MySQL turning autocommit on,
/// which commits.
pub fn ends_or_takes_back(stmt: &str, engine: Engine) -> bool {
    let words = sql::leading_keywords(stmt, 3);
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or("");
    ends_txn(stmt, engine)
        || (word(0) == "ROLLBACK" && (word(1) == "TO" || (matches!(word(1), "WORK" | "TRANSACTION") && word(2) == "TO")))
        || (engine == Engine::MySql && matches!(crate::engine::mysql::dialect::autocommit_set(stmt), Some(Some(true) | None)))
}

/// Whether what `stmt` does to an open transaction isn't in its text: it
/// runs text or code held elsewhere (a prepared statement, `EXECUTE
/// IMMEDIATE`, a procedure, an anonymous block or a compound statement),
/// which may commit or roll back.
pub fn effect_unseen(stmt: &str, engine: Engine) -> bool {
    let run = match engine {
        Engine::MySql => crate::engine::mysql::dialect::run_by(stmt).unwrap_or(stmt),
        _ => stmt,
    };
    let first = sql::leading_keywords(run, 1).into_iter().next().unwrap_or_default();
    safety::runs_a_program(run, engine)
        || matches!(first.as_str(), "EXECUTE" | "EXEC" | "CALL" | "DO" | "DECLARE")
        || (engine == Engine::Oracle && first == "BEGIN")
}

/// PostgreSQL's `PREPARE TRANSACTION`: the open one is set aside.
fn prepares(stmt: &str, engine: Engine) -> bool {
    engine == Engine::Postgres && sql::prepared_as(stmt).is_some()
}

/// Whether a transaction is open after `stmt` ran, from before.
/// `adds_begin`: Jnana begins one before a write ([`guard`]).
fn fold(in_txn: bool, stmt: &str, engine: Engine, adds_begin: bool) -> bool {
    use crate::session::TxnStep;
    if prepares(stmt, engine) {
        return false;
    }
    match TxnStep::of(stmt, engine) {
        TxnStep::Opens | TxnStep::CommitsAndOpens | TxnStep::RollsBackAndOpens => true,
        TxnStep::Commits | TxnStep::RollsBack => false,
        TxnStep::None | TxnStep::Kept => {
            let mode = Mode { read_only: false, confirm_commits: adds_begin, production: false };
            in_txn || matches!(guard(mode, engine, stmt, guard_class(stmt, safety::classify(stmt, engine)), false), Guard::Begin)
        }
    }
}

/// The wrap for one statement now (pure; decisions D1 and D2). `class` is
/// [`guard_class`] of `stmt`.
///
/// Only confirm-commits PostgreSQL and MySQL connections are wrapped
/// (Oracle never autocommits), and only outside a transaction: writes and
/// PostgreSQL DDL open one that waits for Commit. Session and transaction
/// statements run as they are (a PostgreSQL `SET` would be undone by the
/// guard's ROLLBACK), and so does a PostgreSQL statement that cannot run in a
/// transaction block (`VACUUM`…: Jnana asks before it, as for DDL that
/// commits by itself). A read-only connection has the server's read-only
/// mode and needs no wrap.
///
/// A read pays no extra round trip when its text calls nothing that could
/// write (keywords and listed built-ins only): PostgreSQL gets it alone, and
/// MySQL, with autocommit off, gets it and then ROLLBACK (after the rows), so
/// no snapshot or lock is held. Any other read runs in a server read-only
/// transaction, so a write the classifier missed fails on the server. Known
/// gap: a view (or operator, or cast) that hides a writing function commits
/// that write on PostgreSQL; MySQL's ROLLBACK takes it back. One rule for
/// typed SQL and Jnana's own, Production included.
pub fn guard(mode: Mode, engine: Engine, stmt: &str, class: StatementClass, in_txn: bool) -> Guard {
    let caps = engine.capabilities();
    if !mode.confirm_commits || mode.read_only || !caps.begins_explicitly || in_txn {
        return Guard::None;
    }
    if safety::outside_transaction_verb(stmt, engine).is_some() {
        return Guard::None;
    }
    // MySQL's SET GLOBAL and PERSIST, KILL and the like: no transaction
    // holds them, and the server refuses some inside one (read_only, 1192).
    if engine.dialect().at_once_verb(stmt).is_some() {
        return Guard::None;
    }
    // MySQL, MariaDB: none before a statement of the committing list. It
    // commits it anyway, and where it commits nothing (UNLOCK TABLES with
    // none locked, MariaDB's CACHE INDEX) it would be left standing.
    if engine == Engine::MySql && safety::implicit_commit(stmt, engine) {
        return Guard::None;
    }
    // XA START is the transaction: a BEGIN before it is refused (XAER_OUTSIDE).
    if engine == Engine::MySql && matches!(sql::leading_keywords(stmt, 2).as_slice(), [xa, verb] if xa == "XA" && (verb == "START" || verb == "BEGIN")) {
        return Guard::None;
    }
    // Neither a BEGIN before it nor a ROLLBACK after it: both empty what it
    // asks for, and it touches no table, so nothing is held by it.
    if reads_diagnostics(stmt, engine) {
        return Guard::None;
    }
    match class {
        StatementClass::Read if crate::bare_read::calls_nothing_that_writes(stmt, engine) => match engine {
            Engine::MySql => Guard::EndRead,
            Engine::Postgres | Engine::Oracle => Guard::None,
        },
        StatementClass::Read => Guard::ReadTxn,
        StatementClass::Write => Guard::Begin,
        // MySQL DDL commits at once: a BEGIN before it would only open and
        // commit an empty transaction.
        StatementClass::Ddl if caps.transactional_ddl => Guard::Begin,
        StatementClass::Ddl | StatementClass::Transaction | StatementClass::Session => Guard::None,
    }
}

/// Whether `stmt` only reads the server's diagnostics (MySQL, MariaDB): the
/// list and counts of what the statement before it said.
pub(crate) fn reads_diagnostics(stmt: &str, engine: Engine) -> bool {
    if engine != Engine::MySql {
        return false;
    }
    let text = stmt.trim().trim_end_matches(';').to_ascii_uppercase();
    let words: Vec<&str> = text.split_whitespace().collect();
    let squashed = words.concat();
    match words.as_slice() {
        ["SHOW", "WARNINGS" | "ERRORS", ..] | ["GET", "DIAGNOSTICS", ..] | ["GET", "CURRENT" | "STACKED", "DIAGNOSTICS", ..] => true,
        ["SHOW", ..] => squashed.starts_with("SHOWCOUNT(*)WARNINGS") || squashed.starts_with("SHOWCOUNT(*)ERRORS"),
        ["SELECT", ..] => squashed.strip_prefix("SELECT").is_some_and(|list| {
            list.split(',').all(|item| matches!(item.replace("@@SESSION.", "@@").as_str(), "@@ERROR_COUNT" | "@@WARNING_COUNT"))
        }),
        _ => false,
    }
}

/// The class [`guard`] wraps `stmt` as: its own, except a statement whose
/// first word is a misspelled verb (`SELEC`, `UPDTE`, `DELTE`) that no
/// server knows, which is wrapped as a read: the server rejects it, and
/// should it run after all, the read-only transaction stops any write.
/// (Unknown statements otherwise count as writes.)
pub fn guard_class(stmt: &str, class: StatementClass) -> StatementClass {
    if class == StatementClass::Write && misspelled_verb(stmt) { StatementClass::Read } else { class }
}

/// Whether `stmt` starts with a plain word (not a keyword the lexer knows)
/// one edit (a letter added, dropped, changed or two swapped) away from a
/// statement verb.
fn misspelled_verb(stmt: &str) -> bool {
    const VERBS: [&str; 10] = ["SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "CREATE", "ALTER", "TRUNCATE", "VALUES", "EXPLAIN"];
    let first = sql::lex(stmt, sql::LexRules::hint(stmt))
        .into_iter()
        .find(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment));
    let Some(t) = first.filter(|t| t.kind == TokenKind::Ident) else { return false };
    let word = stmt[t.start..t.end].to_ascii_uppercase();
    word.len() >= 4 && VERBS.iter().any(|v| *v != word && one_edit(word.as_bytes(), v.as_bytes()))
}

/// Whether `a` and `b` are at most one insertion, deletion, substitution or
/// adjacent transposition apart.
fn one_edit(a: &[u8], b: &[u8]) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    match long.len() - short.len() {
        0 => {
            let diff: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
            match diff.as_slice() {
                [] | [_] => true,
                [i, j] => *j == i + 1 && a[*i] == b[*j] && a[*j] == b[*i],
                _ => false,
            }
        }
        1 => {
            let i = (0..short.len()).find(|&i| short[i] != long[i]).unwrap_or(short.len());
            short[i..] == long[i + 1..]
        }
        _ => false,
    }
}

/// The statements `exec` sends around a statement for `guard`: before and
/// after (all fixed text, logged as Internal).
pub(crate) fn guard_statements(guard: Guard, engine: Engine) -> (Option<&'static str>, Option<&'static str>) {
    if guard == Guard::None { (None, None) } else { engine.dialect().guard_statements(guard) }
}

/// Whether a generated wrap of `stmt` (the COUNT(*) of a result, paging)
/// can be offered: it only reads.
pub fn is_plain_read(stmt: &str, engine: Engine) -> bool {
    plan::is_read_only(stmt, engine)
}

// ---------------------------------------------------------------------------
// Lexical checks
// ---------------------------------------------------------------------------

/// The words of `stmt` for the switch checks: upper-cased, strings unquoted,
/// without `@`-prefixes, dots and the `SESSION` / `LOCAL` scope words, so
/// `SET @@session.transaction_read_only = 0` reads `SET
/// TRANSACTION_READ_ONLY = 0`.
pub(crate) fn switch_words(stmt: &str, engine: Engine) -> Vec<String> {
    safety::lexemes(stmt, engine)
        .into_iter()
        .filter(|l| !(l.text.starts_with('@') || l.text == "." || l.text == "SESSION" || l.text == "LOCAL"))
        .map(|l| if l.kind == TokenKind::QuotedIdent { l.text.trim_matches(['"', '`']).to_string() } else { l.text })
        .collect()
}

/// Whether `stmt` sets one of `names` to one of `values` (`SET x = v`, `SET
/// x TO v`, also in a list of assignments).
pub(crate) fn assigns(w: &[String], names: &[&str], values: &[&str]) -> bool {
    w.first().is_some_and(|f| f == "SET")
        && w.windows(3).any(|p| {
            names.contains(&p[0].as_str()) && matches!(p[1].as_str(), "=" | "TO" | ":=") && values.contains(&p[2].as_str())
        })
}

pub(crate) fn has_pair(w: &[String], a: &str, b: &str) -> bool {
    w.windows(2).any(|p| p[0] == a && p[1] == b)
}

/// Whether `stmt` would switch the server's read-only mode off (pure,
/// lexical, per engine). Oracle has no session read-only mode (decision D5).
pub fn switches_read_only_off(stmt: &str, engine: Engine) -> bool {
    engine.dialect().switches_read_only_off(stmt)
}

/// Whether `stmt` would switch autocommit on (MySQL; pure, lexical).
pub fn switches_autocommit_on(stmt: &str, engine: Engine) -> bool {
    engine.dialect().switches_autocommit_on(stmt)
}

/// The verb the implicit-commit question names: "ALTER TABLE", "CREATE
/// VIEW" (also for CREATE OR REPLACE VIEW), "TRUNCATE TABLE", "LOCK TABLES";
/// else the first word.
pub fn implicit_commit_verb(stmt: &str) -> String {
    let words = sql::leading_keywords(stmt, 4);
    let first = words.first().map(String::as_str).unwrap_or("");
    let object = match words.get(1).map(String::as_str) {
        Some("OR") => words.get(2).filter(|w| *w == "REPLACE").and(words.get(3)).filter(|w| is_object_word(w)).cloned(),
        Some(w) if is_object_word(w) => Some(w.to_string()),
        Some("TABLES") if matches!(first, "LOCK" | "UNLOCK") => Some("TABLES".into()),
        _ if first == "TRUNCATE" => Some("TABLE".into()),
        _ => None,
    };
    match object {
        Some(object) => format!("{first} {object}"),
        None if first.is_empty() => verb_of(stmt),
        None => first.to_string(),
    }
}

fn is_object_word(w: &str) -> bool {
    matches!(
        w,
        "TABLE" | "VIEW" | "INDEX" | "SEQUENCE" | "PROCEDURE" | "FUNCTION" | "PACKAGE" | "TRIGGER" | "SYNONYM" | "USER"
            | "SCHEMA" | "DATABASE" | "TYPE" | "MATERIALIZED" | "EVENT" | "ROLE" | "TABLESPACE"
    )
}

/// The first word of `stmt`, upper-cased ("statement" when it has none).
fn verb_of(stmt: &str) -> String {
    let w = sql::first_keyword(stmt);
    if w.is_empty() { "statement".into() } else { w }
}

/// `Some((verb, table))` for an UPDATE or DELETE with no WHERE at the top
/// level (a WHERE inside a subquery or a CTE does not count). After a
/// `WITH` clause, the outer statement's verb is the one checked. Also
/// `("TRUNCATE", table)` for a TRUNCATE (it empties the table), on every
/// engine.
pub fn unbounded_write(stmt: &str) -> Option<(String, Option<String>)> {
    unbounded_by(stmt, sql::LexRules::hint(stmt))
}

/// [`unbounded_write`] as `engine`'s server may read `stmt`: asked when any
/// of its readings ([`sql::readings`]) finds no WHERE.
pub fn unbounded_write_on(stmt: &str, engine: Engine) -> Option<(String, Option<String>)> {
    unbounded_write_in(stmt, engine, None)
}

/// [`unbounded_write_on`] in a session whose `settings` are known.
pub fn unbounded_write_in(stmt: &str, engine: Engine, settings: Option<sql::ServerSettings>) -> Option<(String, Option<String>)> {
    let all = sql::readings(stmt, engine.dialect().lex_rules(), settings);
    // A reading under which a string never ends is a syntax error there: it
    // is not what the server runs (`'it\'s'` read without escapes).
    let finished: Vec<sql::LexRules> = all.iter().filter(|rules| sql::finished(stmt, rules)).copied().collect();
    let asked = if finished.is_empty() { &all } else { &finished };
    asked.iter().find_map(|rules| {
        // Every statement the server would read in the text, not the first
        // alone.
        sql::split_ranges(stmt, rules).into_iter().find_map(|at| {
            let piece = &stmt[at];
            let run = match engine {
                Engine::MySql => crate::engine::mysql::dialect::run_by(piece).unwrap_or(piece),
                _ => piece,
            };
            unbounded_by(run, rules)
        })
    })
}

fn unbounded_by(stmt: &str, rules: &sql::LexRules) -> Option<(String, Option<String>)> {
    let tokens: Vec<_> = sql::lex(stmt, rules)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let text = |t: &sql::Token| &stmt[t.start..t.end];
    let first = tokens.first()?;
    // TRUNCATE empties the whole table, as a DELETE with no WHERE would.
    if text(first).eq_ignore_ascii_case("TRUNCATE") {
        let rest = match tokens.get(1) {
            Some(t) if text(t).eq_ignore_ascii_case("TABLE") => &stmt[t.end..],
            Some(t) => &stmt[t.start..],
            None => "",
        };
        return Some(("TRUNCATE".into(), first_table_name(&format!("TABLE {rest}"))));
    }
    if first.kind != TokenKind::Keyword {
        return None;
    }
    // The outer verb: the first word, or after WITH the first top-level
    // statement keyword past the CTEs (whose bodies are in parentheses).
    let outer = if text(first).eq_ignore_ascii_case("WITH") {
        let mut depth = 0i32;
        tokens.iter().position(|t| {
            match text(t) {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            depth == 0
                && t.kind == TokenKind::Keyword
                && matches!(text(t).to_ascii_uppercase().as_str(), "UPDATE" | "DELETE" | "INSERT" | "SELECT" | "MERGE" | "VALUES")
        })?
    } else {
        0
    };
    let verb = text(&tokens[outer]).to_ascii_uppercase();
    if !matches!(verb.as_str(), "UPDATE" | "DELETE") {
        return None;
    }
    let mut depth = 0i32;
    for t in &tokens[outer..] {
        match text(t) {
            "(" => depth += 1,
            ")" => depth -= 1,
            w if depth == 0 && t.kind == TokenKind::Keyword && w.eq_ignore_ascii_case("WHERE") => return None,
            _ => {}
        }
    }
    // A statement the server can't parse (`update t wher id = 1 set …`)
    // never runs: no question, the server's syntax error says what's wrong.
    if malformed_target(&tokens[outer..], stmt) {
        return None;
    }
    Some((verb, first_table_name(&stmt[tokens[outer].start..])))
}

/// Whether an UPDATE / DELETE (from its verb on) is certainly not valid
/// SQL on any engine: after `UPDATE|DELETE [modifiers] [FROM] [ONLY] name
/// [[AS] alias]` comes something no grammar allows there (another word, a
/// literal, an operator), typically a misspelled WHERE taken as the alias.
/// Anything it doesn't recognise as wrong (a parenthesised target, joins,
/// lists, partitions, hints) counts as well formed, so the question stays.
fn malformed_target(tokens: &[sql::Token], stmt: &str) -> bool {
    let text = |t: &sql::Token| -> &str { &stmt[t.start..t.end] };
    let up = |t: &sql::Token| text(t).to_ascii_uppercase();
    let is_word = |t: &sql::Token| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function | TokenKind::QuotedIdent);
    let Some(verb) = tokens.first().map(up) else { return false };
    let mut i = 1;
    // Modifiers: MySQL LOW_PRIORITY / QUICK / IGNORE, then FROM and ONLY.
    while tokens.get(i).is_some_and(|t| matches!(up(t).as_str(), "LOW_PRIORITY" | "QUICK" | "IGNORE")) {
        i += 1;
    }
    if verb == "DELETE" && tokens.get(i).is_some_and(|t| up(t) == "FROM") {
        i += 1;
    }
    if tokens.get(i).is_some_and(|t| up(t) == "ONLY") {
        i += 1;
    }
    // The target name: a word, then `.word` / `.*` / `*` parts.
    match tokens.get(i) {
        Some(t) if is_word(t) => i += 1,
        _ => return false,
    }
    // Also Oracle's `@dblink`.
    while let Some(t) = tokens.get(i) {
        match text(t) {
            "." | "*" | "@" => i += 1,
            w if w.starts_with('@') => i += 1,
            _ if is_word(t) && tokens.get(i - 1).is_some_and(|p| matches!(text(p), "." | "@")) => i += 1,
            _ => break,
        }
    }
    // Words that may follow the target (or its alias).
    let follows = |w: &str| {
        matches!(
            w,
            "SET" | "," | "@" | "(" | ";" | "JOIN" | "INNER" | "LEFT" | "RIGHT" | "FULL" | "CROSS" | "NATURAL" | "STRAIGHT_JOIN"
                | "OUTER" | "PARTITION" | "SUBPARTITION" | "USE" | "FORCE" | "IGNORE" | "USING" | "RETURNING" | "RETURN"
                | "ORDER" | "LIMIT" | "FROM" | "LOG" | "WHERE" | "AS" | "SAMPLE"
        )
    };
    let next = match tokens.get(i) {
        None => return false,
        Some(t) if matches!(t.kind, TokenKind::Semicolon | TokenKind::SlashLine) => return false,
        Some(t) => t,
    };
    if follows(&up(next)) {
        if up(next) != "AS" {
            return false;
        }
        // `AS alias`: the alias must be a word.
        i += 1;
        match tokens.get(i) {
            Some(t) if is_word(t) => i += 1,
            _ => return true,
        }
    } else if is_word(next) {
        // The alias.
        i += 1;
    } else {
        // A literal or an operator (not `=`-less punctuation) right after
        // the target.
        return matches!(next.kind, TokenKind::String | TokenKind::Number | TokenKind::Operator);
    }
    // After the alias: only what may follow a target. A literal, an operator
    // or another word there is wrong.
    match tokens.get(i) {
        None => false,
        Some(t) if matches!(t.kind, TokenKind::Semicolon | TokenKind::SlashLine) => false,
        Some(t) if follows(&up(t)) => up(t) == "AS",
        Some(t) => is_word(t) || matches!(t.kind, TokenKind::String | TokenKind::Number | TokenKind::Operator),
    }
}

fn unquote(ident: &str) -> String {
    let b = ident.as_bytes();
    if b.len() >= 2 && matches!((b[0], b[b.len() - 1]), (b'"', b'"') | (b'`', b'`') | (b'[', b']')) {
        ident[1..ident.len() - 1].to_string()
    } else {
        ident.to_string()
    }
}

/// The first (possibly qualified) name after FROM, INTO, UPDATE, JOIN or TABLE.
fn first_table_name(sql: &str) -> Option<String> {
    let tokens: Vec<_> = sql::lex(sql, sql::LexRules::hint(sql))
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let text = |i: usize| &sql[tokens[i].start..tokens[i].end];
    let is_name = |i: usize| matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Function);
    for i in 0..tokens.len() {
        if tokens[i].kind != TokenKind::Keyword {
            continue;
        }
        let kw = text(i).to_ascii_uppercase();
        if !matches!(kw.as_str(), "FROM" | "INTO" | "UPDATE" | "JOIN" | "TABLE") {
            continue;
        }
        let mut j = i + 1;
        while j < tokens.len()
            && tokens[j].kind == TokenKind::Keyword
            && matches!(text(j).to_ascii_uppercase().as_str(), "IF" | "NOT" | "EXISTS" | "ONLY")
        {
            j += 1;
        }
        if j >= tokens.len() || !is_name(j) {
            continue;
        }
        let mut name = unquote(text(j));
        while j + 2 < tokens.len() && text(j + 1) == "." && is_name(j + 2) {
            name.push('.');
            name.push_str(&unquote(text(j + 2)));
            j += 2;
        }
        return Some(name);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use Engine::*;

    const NAME: &str = "nfs-prod";

    fn mode(read_only: bool, confirm_commits: bool) -> Mode {
        Mode { read_only, confirm_commits, production: false }
    }

    const PLAIN: Mode = Mode { read_only: false, confirm_commits: false, production: false };
    const RO: Mode = Mode { read_only: true, confirm_commits: false, production: false };
    const CC: Mode = Mode { read_only: false, confirm_commits: true, production: false };
    const ASK: GatePrefs = GatePrefs { confirm_unbounded_writes: true };
    const QUIET: GatePrefs = GatePrefs { confirm_unbounded_writes: false };

    fn idle() -> GateState {
        GateState::idle(Epoch::FIRST)
    }

    /// What an agent never sends into a transaction that isn't its own, in
    /// each engine's words.
    #[test]
    fn what_ends_or_takes_back_a_transaction() {
        for (engine, stmt) in [
            (Postgres, "COMMIT"),
            (Postgres, "END"),
            (Postgres, "ABORT"),
            (Postgres, "ROLLBACK AND CHAIN"),
            (Postgres, "rollback work to savepoint a"),
            (Postgres, "PREPARE TRANSACTION 'x'"),
            (MySql, "BEGIN"),
            (MySql, "START TRANSACTION"),
            (MySql, "ROLLBACK TO a"),
            (MySql, "SET autocommit = 1"),
            (MySql, "SET PASSWORD = 'x'"),
            (MySql, "RESET MASTER"),
            (MySql, "START REPLICA"),
            (MySql, "DROP TABLE t"),
            (Oracle, "ROLLBACK"),
            (Oracle, "ROLLBACK TO SAVEPOINT a"),
            (Oracle, "TRUNCATE TABLE t"),
        ] {
            assert!(ends_or_takes_back(stmt, engine), "{engine:?} {stmt}");
        }
        for (engine, stmt) in [
            (Postgres, "BEGIN"),
            (Postgres, "SAVEPOINT a"),
            (Postgres, "RELEASE SAVEPOINT a"),
            (Postgres, "DROP TABLE t"),
            (Postgres, "SELECT 'rollback'"),
            (MySql, "SET autocommit = 0"),
            (MySql, "UPDATE t SET a = 1"),
            (Oracle, "ALTER SESSION SET nls_date_format = 'YYYY'"),
        ] {
            assert!(!ends_or_takes_back(stmt, engine), "{engine:?} {stmt}");
        }
    }

    /// Text or code held elsewhere, one of each word group.
    #[test]
    fn what_a_statement_does_can_be_out_of_its_text() {
        for (engine, stmt) in [
            (Postgres, "EXECUTE s"),
            (MySql, "EXECUTE IMMEDIATE 'ROLLBACK'"),
            (MySql, "CALL p()"),
            (Postgres, "DO $$ BEGIN END $$"),
            (Oracle, "BEGIN p; END;"),
            (Oracle, "DECLARE n NUMBER; BEGIN NULL; END;"),
            (MySql, "BEGIN NOT ATOMIC ROLLBACK; END"),
        ] {
            assert!(effect_unseen(stmt, engine), "{engine:?} {stmt}");
        }
        for (engine, stmt) in [(Postgres, "SELECT 'call'"), (Postgres, "BEGIN"), (MySql, "UPDATE t SET a = 1"), (Oracle, "SELECT 1 FROM dual")] {
            assert!(!effect_unseen(stmt, engine), "{engine:?} {stmt}");
        }
    }

    /// Every write waits for COMMIT: a plain connection (no environment,
    /// Confirm commits never set) on PostgreSQL and MySQL begins a
    /// transaction for a write and leaves it open.
    #[test]
    fn a_write_on_a_plain_connection_waits_for_commit() {
        for engine in [Postgres, MySql] {
            let mode = Mode::of(&ConnectionProfile::new(engine));
            assert_eq!(guard(mode, engine, "UPDATE t SET a = 1", StatementClass::Write, false), Guard::Begin, "{engine:?}");
            assert_eq!(guard(mode, engine, "UPDATE t SET a = 1", StatementClass::Write, true), Guard::None, "{engine:?}: already open");
        }
    }

    /// A read that calls nothing that could write is sent bare (MySQL's
    /// closing ROLLBACK aside); any other call keeps the read-only
    /// transaction; nothing is rolled back inside a transaction.
    #[test]
    fn only_a_read_that_could_write_is_wrapped() {
        use Engine::{MySql, Oracle, Postgres};
        let sent = |engine: Engine, stmt: &str, in_txn: bool, mode: Mode| {
            guard_statements(guard(mode, engine, stmt, safety::classify(stmt, engine), in_txn), engine)
        };
        let none = (None, None);
        let bare = [
            "SELECT 1",
            "SELECT * FROM t WHERE a IN (1, 2) AND (b = 'f(' OR EXISTS (SELECT 1 FROM u))",
            "SELECT status, COUNT(*) AS n, max(total) FROM orders GROUP BY status HAVING count(*) > (1)",
            "SELECT COALESCE(lower(name), 'x'), CAST(a AS numeric(10, 2)) FROM t ORDER BY date_trunc('day', at)",
            "WITH r AS (SELECT row_number() OVER (ORDER BY id) FROM t) SELECT * FROM r",
            "(SELECT 1) UNION (SELECT 2)",
            "SELECT 1 -- nextval(x)",
        ];
        for stmt in bare {
            assert_eq!(sent(Postgres, stmt, false, CC), none, "{stmt}");
            assert_eq!(sent(MySql, stmt, false, CC), (None, Some("ROLLBACK")), "{stmt}");
        }
        assert_eq!(sent(Postgres, "SELECT pg_catalog.lower('A')", false, CC), none);
        let wrapped = [
            "SELECT f()",
            "SELECT nextval('s')",
            "SELECT setval('s', 1)",
            "SELECT count(*), my_fn(id) FROM t",
            "SELECT pg_terminate_backend(1)",
            "SELECT lo_unlink(1)",
            "SELECT * FROM dblink('c', 'DELETE FROM t') AS d(a int)",
            "SELECT public.lower('A')",
            "SELECT \"lower\"('A')",
            "SELECT app.pg_catalog.lower('A')",
            "SELECT * FROM t WHERE CAST(nextval('s') AS int) > 0",
        ];
        for stmt in wrapped {
            assert_eq!(sent(Postgres, stmt, false, CC), (Some("BEGIN READ ONLY"), Some("ROLLBACK")), "{stmt}");
        }
        for stmt in ["SELECT get_lock('a', 1)", "SELECT NEXT VALUE FOR s", "SELECT s.nextval", "SELECT /*!50000 f() */ 1", "SELECT `f`()"] {
            assert_eq!(sent(MySql, stmt, false, CC), (Some("START TRANSACTION READ ONLY"), Some("ROLLBACK")), "{stmt}");
        }
        for stmt in ["SELECT 1", "SELECT f()"] {
            for engine in [Postgres, MySql, Oracle] {
                assert_eq!(sent(engine, stmt, true, CC), none, "{engine:?} in a transaction: {stmt}");
                assert_eq!(sent(engine, stmt, false, RO), none, "{engine:?} read-only: {stmt}");
            }
            assert_eq!(sent(Oracle, stmt, false, CC), none, "{stmt}");
        }
    }

    #[test]
    fn a_refused_read_only_write_says_how_to_run_it() {
        for server in ["ERROR 25006: cannot execute nextval() in a read-only transaction", "ERROR 1792 (25006): Cannot execute statement in a READ ONLY transaction."] {
            let mut said = server.to_string();
            explain_read_only_refusal(&mut said);
            assert_eq!(said, format!("{server}\n{READ_ONLY_READ_HINT}"));
        }
        let mut other = "ERROR 42703: column \"x\" does not exist".to_string();
        explain_read_only_refusal(&mut other);
        assert_eq!(other, "ERROR 42703: column \"x\" does not exist");
    }

    /// A run that builds on a transaction goes only while it is open, or
    /// after it committed; one that expects none is never asked.
    #[test]
    fn a_run_that_builds_on_a_transaction_needs_it_open_or_committed() {
        let (mine, other) = (TxnId::for_test(1), TxnId::for_test(2));
        let none = GateState::idle(Epoch::FIRST);
        assert!(!txn_gone(Some(mine), &in_txn(), |_| false), "still open");
        assert!(txn_gone(Some(mine), &none, |_| false), "rolled back");
        assert!(txn_gone(Some(other), &in_txn(), |_| false), "another is open now");
        assert!(!txn_gone(Some(mine), &none, |t| t == mine), "committed");
        assert!(!txn_gone(None, &none, |_| false), "the user's runs expect none");
    }

    /// MySQL and Oracle DDL commits: a file of two of them leaves the last
    /// commit another transaction than the one its run started on, so only
    /// its first part may expect that one.
    #[test]
    fn a_later_part_after_the_files_own_commits_expects_nothing() {
        let (mine, second) = (TxnId::for_test(1), TxnId::for_test(2));
        let committed = |t| t == second;
        let after_both = GateState::idle(Epoch::FIRST);
        assert!(txn_gone(Some(mine), &after_both, committed), "carried on, it would refuse the migration half way");
        assert!(!txn_gone(None, &after_both, committed));
    }

    fn in_txn() -> GateState {
        GateState { epoch: Epoch::FIRST, txn: Some(TxnId::for_test(1)), open: Some((2, false)), settings: None }
    }

    fn eval(mode: Mode, engine: Engine, source: Source, script: &str) -> Verdict {
        eval_in(mode, engine, idle(), source, script)
    }

    fn eval_in(mode: Mode, engine: Engine, state: GateState, source: Source, script: &str) -> Verdict {
        let statements = sql::split_statements(script, engine);
        evaluate(mode, engine, ASK, state, source, &statements, NAME)
    }

    fn refused(v: &Verdict) -> Option<RefuseReason> {
        if let Verdict::Refuse(r) = v { Some(r.reason.clone()) } else { None }
    }

    fn reasons(v: Verdict) -> Vec<&'static str> {
        match v {
            Verdict::Confirm(r) => r.iter().map(Reason::kind).collect(),
            _ => Vec::new(),
        }
    }

    fn guard_of(mode: Mode, engine: Engine, stmt: &str) -> Guard {
        guard(mode, engine, stmt, safety::classify(stmt, engine), false)
    }

    #[test]
    fn r3_worst_cases() {
        // A function that writes, behind a SELECT: allowed, but in a server
        // read-only transaction on confirm-commits.
        assert_eq!(eval(CC, Postgres, Source::Typed, "SELECT f()"), Verdict::Allow);
        assert_eq!(guard_of(CC, Postgres, "SELECT f()"), Guard::ReadTxn);
        assert_eq!(guard_of(CC, MySql, "SELECT f()"), Guard::ReadTxn);
        // A CTE that deletes is a write.
        let cte = "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d";
        assert_eq!(safety::classify(cte, Postgres), StatementClass::Write);
        assert_eq!(guard_of(CC, Postgres, cte), Guard::Begin);
        assert_eq!(refused(&eval(RO, Postgres, Source::Typed, cte)), Some(RefuseReason::ReadOnly));
        // CALL is a write everywhere (decision D2): Begin, or Oracle's implicit transaction.
        assert_eq!(guard_of(CC, Postgres, "CALL p()"), Guard::Begin);
        assert_eq!(guard_of(CC, MySql, "CALL p()"), Guard::Begin);
        assert_eq!(guard_of(CC, Oracle, "CALL p()"), Guard::None);
        assert_eq!(eval(CC, MySql, Source::Typed, "CALL p()"), Verdict::Allow, "no MayCommitItself (D2)");
        // PL/SQL blocks write.
        for block in ["BEGIN UPDATE t SET a=1; END;", "DECLARE n NUMBER; BEGIN UPDATE t SET a = n; END;"] {
            assert_eq!(safety::classify(block, Oracle), StatementClass::Write);
            assert_eq!(refused(&eval(RO, Oracle, Source::Typed, block)), Some(RefuseReason::ReadOnly));
        }
        // MySQL executable comments.
        assert_eq!(refused(&eval(RO, MySql, Source::Typed, "/*!50000 DELETE FROM t */")), Some(RefuseReason::ReadOnly));
        assert_eq!(guard_of(CC, MySql, "/*!50000 DELETE FROM t */"), Guard::Begin);
    }

    #[test]
    fn a_statement_that_takes_effect_at_once_hides_no_later_question() {
        let asked = |mode, state, script: &[&str]| {
            let script: Vec<String> = script.iter().map(|s| s.to_string()).collect();
            match evaluate(mode, MySql, GatePrefs { confirm_unbounded_writes: true }, state, Source::Typed, &script, "local") {
                Verdict::Confirm(reasons) => reasons,
                _ => Vec::new(),
            }
        };
        let commit = |reasons: &[Reason]| {
            reasons.iter().find_map(|r| match r {
                Reason::ImplicitCommit { verb, .. } => Some(verb.clone()),
                _ => None,
            })
        };
        let unbounded = |reasons: &[Reason]| reasons.iter().any(|r| matches!(r, Reason::UnboundedWrite { .. }));
        for first in ["PURGE BINARY LOGS BEFORE NOW()", "SET GLOBAL read_only = 1", "KILL 7"] {
            // With Confirm commits, or a change open.
            for (mode, state) in [(CC, GateState::idle(Epoch::FIRST)), (PLAIN, in_txn())] {
                assert_eq!(commit(&asked(mode, state, &[first, "DROP TABLE x"])).as_deref(), Some("DROP TABLE"), "{first}");
                assert!(unbounded(&asked(mode, state, &[first, "DELETE FROM t"])), "{first}");
            }
            // Neither: no question of commits, the write without WHERE still asked.
            let idle = GateState::idle(Epoch::FIRST);
            assert_eq!(commit(&asked(PLAIN, idle, &[first, "DROP TABLE x"])), None, "{first}");
            assert!(unbounded(&asked(PLAIN, idle, &[first, "DELETE FROM t"])), "{first}");
        }
        // The list's own, MariaDB's exceptions too, ask whatever the server.
        for (mode, state) in [(CC, GateState::idle(Epoch::FIRST)), (PLAIN, in_txn())] {
            assert!(commit(&asked(mode, state, &["CACHE INDEX t IN default", "DROP TABLE x"])).is_some());
        }
        assert!(asked(PLAIN, GateState::idle(Epoch::FIRST), &["CACHE INDEX t IN default", "SELECT 1"]).is_empty());
    }

    #[test]
    fn guards() {
        assert_eq!(guard_of(PLAIN, Postgres, "UPDATE t SET a = 1"), Guard::None);
        assert_eq!(guard_of(CC, Postgres, "SET search_path TO x"), Guard::None);
        assert_eq!(guard_of(CC, Postgres, "BEGIN"), Guard::None);
        assert_eq!(guard_of(CC, Postgres, "CREATE TABLE x (a int)"), Guard::Begin);
        assert_eq!(guard_of(CC, MySql, "CREATE TABLE x (a int)"), Guard::None);
        assert_eq!(guard_of(CC, Oracle, "SELECT 1 FROM dual"), Guard::None);
        assert_eq!(guard_of(mode(true, true), Postgres, "SELECT 1"), Guard::None, "the server is read-only");
        assert_eq!(guard_of(CC, Postgres, "VACUUM t"), Guard::None, "can't run in a transaction");
        assert_eq!(takes_effect_at_once("PURGE BINARY LOGS BEFORE NOW()", MySql).as_deref(), Some("PURGE BINARY LOGS"));
        assert!(leaves_transaction_open("PURGE BINARY LOGS"), "no \"commits\" in its question");
        for sql in ["SET GLOBAL read_only = 1", "SET PERSIST max_connections = 200", "KILL 7", "XA START 'x1'", "xa begin 'x1'"] {
            assert_eq!(guard_of(CC, MySql, sql), Guard::None, "{sql}: no transaction holds it");
        }
        // Nor before the committing list, on both servers.
        for sql in [
            "UNLOCK TABLES",
            "LOCK TABLES t WRITE",
            "CACHE INDEX t IN default",
            "LOAD INDEX INTO CACHE t",
            "CHANGE MASTER TO master_host = 'x'",
            "FLUSH TABLES",
            "SET PASSWORD = 'x'",
            "SET DEFAULT ROLE r TO u",
        ] {
            assert_eq!(guard_of(CC, MySql, sql), Guard::None, "{sql}");
        }
        for sql in ["SET PASSWORD = 'x'", "SET PASSWORD FOR u = 'x'", "SET DEFAULT ROLE r", "SET DEFAULT ROLE r FOR u"] {
            assert!(safety::implicit_commit(sql, MySql) && takes_effect_at_once(sql, MySql).is_some(), "{sql}: on the list");
        }
        // What reads the server's diagnostics gets no BEGIN and no ROLLBACK,
        // which would empty them.
        for sql in ["SHOW WARNINGS", "show errors limit 3;", "SHOW COUNT(*) ERRORS", "SELECT @@error_count, @@session.warning_count", "GET DIAGNOSTICS @n = NUMBER"] {
            assert_eq!(guard_of(CC, MySql, sql), Guard::None, "{sql}");
        }
        assert_eq!(guard_of(CC, MySql, "SELECT @@error_count, a FROM t"), Guard::EndRead);
        assert_eq!(guard_of(CC, Postgres, "CREATE INDEX CONCURRENTLY i ON t (a)"), Guard::None);
        assert_eq!(guard(CC, Postgres, "UPDATE t SET a = 1", StatementClass::Write, true), Guard::None, "inside a transaction");
        assert_eq!(guard_statements(Guard::ReadTxn, Postgres), (Some("BEGIN READ ONLY"), Some("ROLLBACK")));
        assert_eq!(guard_statements(Guard::ReadTxn, MySql), (Some("START TRANSACTION READ ONLY"), Some("ROLLBACK")));
        assert_eq!(guard_statements(Guard::Begin, MySql), (Some("START TRANSACTION"), None));
    }

    #[test]
    fn read_only_switches() {
        let pg = [
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            "set default_transaction_read_only to off",
            "SET SESSION default_transaction_read_only = false",
            "SET LOCAL transaction_read_only = 0",
            "SET default_transaction_read_only = 'off'",
            "RESET default_transaction_read_only",
            "RESET transaction_read_only",
            "RESET ALL",
            "DISCARD ALL",
            "BEGIN READ WRITE",
            "START TRANSACTION ISOLATION LEVEL SERIALIZABLE, READ WRITE",
            "SET TRANSACTION READ WRITE",
            "SELECT set_config('default_transaction_read_only', 'off', false)",
            "select SET_CONFIG( 'transaction_read_only','on',true)",
        ];
        for s in pg {
            assert!(switches_read_only_off(s, Postgres), "{s}");
            for source in [Source::Typed, Source::Generated, Source::Setup, Source::Explain { analyze: false }] {
                assert_eq!(refused(&eval(RO, Postgres, source, s)), Some(RefuseReason::ReadOnlySwitch), "{s} {source:?}");
            }
            assert_eq!(eval(RO, Postgres, Source::Internal, s), Verdict::Allow);
        }
        let my = [
            "SET SESSION TRANSACTION READ WRITE",
            "SET GLOBAL TRANSACTION READ WRITE",
            "SET TRANSACTION READ WRITE",
            "SET @@session.transaction_read_only = 0",
            "SET @@transaction_read_only = OFF",
            "SET SESSION tx_read_only = 0",
            "set transaction_read_only=0",
            "START TRANSACTION READ WRITE",
            "/*!80000 SET SESSION transaction_read_only = 0 */",
        ];
        for s in my {
            assert!(switches_read_only_off(s, MySql), "{s}");
            assert_eq!(refused(&eval(RO, MySql, Source::Setup, s)), Some(RefuseReason::ReadOnlySwitch), "{s}");
        }
        // Near misses.
        for s in ["SET search_path TO app", "SELECT set_config('search_path', 'app', false)", "SHOW transaction_read_only",
            "SET default_transaction_read_only = on", "BEGIN READ ONLY", "SET TRANSACTION READ ONLY", "RESET search_path"]
        {
            assert!(!switches_read_only_off(s, Postgres), "{s}");
            assert_eq!(eval(RO, Postgres, Source::Typed, s), Verdict::Allow, "{s}");
        }
        assert!(!switches_read_only_off("SET @@session.transaction_read_only = 1", MySql));
        assert!(!switches_read_only_off("SET TRANSACTION READ WRITE", Oracle), "decision D5");
        // Not refused without read-only.
        assert_eq!(eval(PLAIN, Postgres, Source::Typed, "RESET ALL"), Verdict::Allow);
    }

    #[test]
    fn autocommit_switches() {
        for s in ["SET autocommit=1", "SET @@autocommit = ON", "SET SESSION autocommit = 1", "set @@session.autocommit=true"] {
            assert!(switches_autocommit_on(s, MySql), "{s}");
            assert_eq!(refused(&eval(CC, MySql, Source::Typed, s)), Some(RefuseReason::AutocommitSwitch), "{s}");
            assert_eq!(refused(&eval(CC, MySql, Source::Setup, s)), Some(RefuseReason::AutocommitSwitch), "{s}");
            assert_eq!(eval(PLAIN, MySql, Source::Typed, s), Verdict::Allow, "not without confirm-commits");
        }
        assert!(!switches_autocommit_on("SET autocommit = 0", MySql));
        assert!(!switches_autocommit_on("SET autocommit = 1", Postgres));
    }

    #[test]
    fn unbounded_writes() {
        let v = eval(PLAIN, Postgres, Source::Typed, "DELETE FROM orders");
        assert_eq!(v, Verdict::Confirm(vec![Reason::UnboundedWrite { verb: "DELETE".into(), table: Some("orders".into()) }]));
        let statements = vec!["DELETE FROM orders".to_string()];
        assert_eq!(evaluate(PLAIN, Postgres, QUIET, idle(), Source::Typed, &statements, NAME), Verdict::Allow, "preference off");
        assert_eq!(eval(PLAIN, Postgres, Source::Generated, "DELETE FROM orders"), Verdict::Allow, "typed only");
        // The moved tests.
        assert_eq!(unbounded_write("DELETE FROM orders"), Some(("DELETE".into(), Some("orders".into()))));
        assert_eq!(unbounded_write("update shop.t set a = (select 1 where true)"), Some(("UPDATE".into(), Some("shop.t".into()))));
        assert_eq!(unbounded_write("DELETE FROM orders WHERE id = 1"), None);
        assert_eq!(unbounded_write("-- note\nupdate t set a = 1 where b"), None);
        assert_eq!(unbounded_write("SELECT * FROM t"), None);
        assert_eq!(unbounded_write("INSERT INTO t VALUES (1)"), None);
        // After a WITH clause: the outer statement counts, a WHERE in a CTE does not.
        assert_eq!(
            unbounded_write("WITH old AS (SELECT id FROM t WHERE created < now()) DELETE FROM orders"),
            Some(("DELETE".into(), Some("orders".into())))
        );
        assert_eq!(
            unbounded_write("with x as (select 1) update shop.t set a = 1"),
            Some(("UPDATE".into(), Some("shop.t".into())))
        );
        assert_eq!(unbounded_write("WITH old AS (SELECT id FROM t) DELETE FROM orders WHERE id IN (SELECT id FROM old)"), None);
        // A statement no server parses is not asked about: the server's
        // syntax error comes back instead (a misspelled WHERE).
        for broken in [
            "update jnana_b wher name='ravi' SET v = 1",
            "UPDATE t whre id = 1",
            "delete from orders wher id = 1",
            "DELETE FROM orders 'x'",
            "UPDATE t AS a b SET v = 1",
        ] {
            assert_eq!(unbounded_write(broken), None, "{broken}");
        }
        // Valid shapes keep the question.
        for valid in [
            "UPDATE t SET v = 1",
            "update jnana_b b set v = 1",
            "UPDATE t AS a SET v = 1",
            "UPDATE ONLY t * SET v = 1",
            "UPDATE LOW_PRIORITY IGNORE shop.t SET v = 1",
            "UPDATE t1 a INNER JOIN t2 b ON a.id = b.id SET a.v = b.v",
            "UPDATE t1, t2 SET t1.v = t2.v",
            "UPDATE t PARTITION (p0) SET v = 1",
            "UPDATE t@remote SET v = 1",
            "UPDATE (SELECT * FROM t) SET v = 1",
            "DELETE FROM orders o",
            "DELETE FROM orders;",
            "DELETE orders",
            "DELETE FROM ONLY orders",
            "DELETE FROM t USING u",
            "DELETE FROM t RETURNING id",
            "DELETE FROM t ORDER BY id LIMIT 10",
            "DELETE t1 FROM t1 JOIN t2 ON t1.id = t2.id",
            "DELETE t1.* FROM t1",
            "DELETE FROM t x LOG ERRORS INTO err",
            "DELETE FROM `Orders`",
        ] {
            assert!(unbounded_write(valid).is_some(), "{valid}");
        }
        // A misspelled verb is guarded as a read (the server rejects it; a
        // read-only transaction would stop a write), not with a BEGIN.
        for typo in ["SELEC 1", "selcet * from t", "UPDTE t SET v = 1", "DELTE FROM t", "INSRT INTO t VALUES (1)", "-- x\nSELECTT 1"] {
            assert_eq!(guard_class(typo, StatementClass::Write), StatementClass::Read, "{typo}");
        }
        // COPY over psql's protocol never reaches the server, from a tab or
        // an agent; one to or from a file does.
        for copy in [
            "COPY t FROM STDIN",
            "-- x\ncopy (select 1)  to   stdout",
            "COPY (SELECT 1)TO STDOUT",
            "COPY t (a, b) FROM /* c */ stdin WITH CSV",
        ] {
            assert!(
                matches!(eval(PLAIN, Postgres, Source::Typed, copy), Verdict::Refuse(r) if r.reason == RefuseReason::CopyProtocol && r.message.contains("which Jnana doesn't use")),
                "{copy}"
            );
        }
        for file in [
            "COPY t FROM '/tmp/t.csv'",
            "COPY t (copied_from, stdin_log) FROM '/tmp/t.csv'",
            "COPY (SELECT sent FROM stdin) TO '/tmp/t.csv'",
            "COPY t FROM '/tmp/from stdin.csv' -- to stdout",
            "COPY t TO '/tmp/t.csv' /* not from stdin */",
        ] {
            assert!(!matches!(eval(PLAIN, Postgres, Source::Typed, file), Verdict::Refuse(_)), "{file}");
        }
        for not_typo in ["UPDATE t SET v = 1", "VACUUM t", "COPY t FROM STDIN", "REFRESH MATERIALIZED VIEW v", "FOO 1", "SET x = 1"] {
            assert_eq!(guard_class(not_typo, StatementClass::Write), StatementClass::Write, "{not_typo}");
        }
        assert_eq!(guard_class("SELEC 1", StatementClass::Ddl), StatementClass::Ddl, "only unknown writes");
        // TRUNCATE empties the table: asked like a DELETE with no WHERE.
        assert_eq!(unbounded_write("TRUNCATE orders"), Some(("TRUNCATE".into(), Some("orders".into()))));
        assert_eq!(unbounded_write("truncate table shop.orders"), Some(("TRUNCATE".into(), Some("shop.orders".into()))));
        assert_eq!(unbounded_write("TRUNCATE TABLE ONLY orders RESTART IDENTITY"), Some(("TRUNCATE".into(), Some("orders".into()))));
        assert_eq!(unbounded_write("-- clear\nTRUNCATE \"Orders\""), Some(("TRUNCATE".into(), Some("Orders".into()))));
        for engine in [Postgres, MySql, Oracle] {
            assert_eq!(
                eval(PLAIN, engine, Source::Typed, "TRUNCATE TABLE orders"),
                Verdict::Confirm(vec![Reason::UnboundedWrite { verb: "TRUNCATE".into(), table: Some("orders".into()) }]),
                "{engine:?}"
            );
        }
    }

    #[test]
    fn implicit_commits() {
        let ask = |engine, sql| match eval(CC, engine, Source::Typed, sql) {
            Verdict::Confirm(r) => r.into_iter().find_map(|r| match r {
                Reason::ImplicitCommit { verb, engine: e } => {
                    assert_eq!(e, engine);
                    Some(verb)
                }
                _ => None,
            }),
            _ => None,
        };
        // Today's `txn::implicit_commit` table.
        assert_eq!(ask(Oracle, "ALTER TABLE t ADD reviewed_by varchar2(30)").as_deref(), Some("ALTER TABLE"));
        assert_eq!(ask(MySql, "drop index i on t").as_deref(), Some("DROP INDEX"));
        assert_eq!(ask(MySql, "TRUNCATE t").as_deref(), Some("TRUNCATE TABLE"));
        assert_eq!(ask(Oracle, "CREATE OR REPLACE VIEW v AS SELECT 1 FROM dual").as_deref(), Some("CREATE VIEW"));
        assert_eq!(ask(MySql, "LOCK TABLES t WRITE").as_deref(), Some("LOCK TABLES"));
        assert_eq!(ask(Postgres, "ALTER TABLE t ADD c int"), None);
        assert_eq!(ask(Oracle, "UPDATE t SET a = 1 WHERE id = 1"), None);
        assert_eq!(ask(Oracle, "SELECT 1 FROM dual"), None);
        // Folded through the script: BEGIN first changes nothing.
        assert_eq!(ask(MySql, "BEGIN; ALTER TABLE t ADD c int").as_deref(), Some("ALTER TABLE"));
        // Only on confirm-commits, and only for typed and generated SQL.
        assert_eq!(eval(PLAIN, MySql, Source::Typed, "ALTER TABLE t ADD c int"), Verdict::Allow);
        assert_eq!(eval(CC, MySql, Source::Setup, "ALTER TABLE t ADD c int"), Verdict::Allow);
        assert_eq!(reasons(eval(CC, MySql, Source::Generated, "ALTER TABLE t ADD c int")), ["implicit commit"]);
    }

    /// A statement that commits by itself asks while a transaction is
    /// open, Confirm commits or not: it would commit those writes too.
    #[test]
    fn implicit_commits_ask_while_a_transaction_is_open() {
        for engine in [MySql, Oracle] {
            let ddl = "ALTER TABLE t ADD c int";
            assert_eq!(eval_in(PLAIN, engine, idle(), Source::Typed, ddl), Verdict::Allow, "{engine:?}: nothing open");
            assert_eq!(reasons(eval_in(PLAIN, engine, in_txn(), Source::Typed, ddl)), ["implicit commit"], "{engine:?}");
            assert_eq!(reasons(eval_in(PLAIN, engine, in_txn(), Source::Generated, ddl)), ["implicit commit"], "{engine:?}");
            assert_eq!(eval_in(PLAIN, engine, in_txn(), Source::Setup, ddl), Verdict::Allow, "{engine:?}: setup SQL");
            // Opened earlier in the same script.
            assert_eq!(reasons(eval_in(PLAIN, engine, idle(), Source::Typed, "INSERT INTO t VALUES (1); ALTER TABLE t ADD c int")).len(), usize::from(engine == Oracle));
            // Closed earlier in the script: nothing open when it runs.
            assert_eq!(eval_in(PLAIN, engine, in_txn(), Source::Typed, "COMMIT; ALTER TABLE t ADD c int"), Verdict::Allow, "{engine:?}");
        }
        assert_eq!(reasons(eval_in(PLAIN, MySql, idle(), Source::Typed, "BEGIN; ALTER TABLE t ADD c int")), ["implicit commit"]);
        // PostgreSQL's DDL is transactional: nothing to ask.
        assert_eq!(eval_in(PLAIN, Postgres, in_txn(), Source::Typed, "ALTER TABLE t ADD c int"), Verdict::Allow);
        // The question.
        for (verb, said) in [
            ("SHUTDOWN", "SHUTDOWN stops the server: the open transaction (2 writes) is lost."),
            ("RESTART", "RESTART stops the server: the open transaction (2 writes) is lost."),
            ("KILL", "KILL takes effect at once and can’t be rolled back; the open transaction stays open, unless this kills your own connection."),
            ("SET PERSIST", "SET PERSIST is saved at once and can’t be rolled back; the open transaction stays open."),
            ("ALTER SYSTEM", "ALTER SYSTEM is saved at once and can’t be rolled back; the open transaction stays open."),
        ] {
            assert_eq!(implicit_commit_question(verb, Some((2, false))).as_deref(), Some(said));
        }
        // What was open is followed through a script.
        assert_eq!(open_after(Some((1, false)), "COMMIT", Postgres, true), None);
        assert_eq!(open_after(None, "BEGIN", MySql, true), Some((0, false)));
        assert_eq!(open_after(Some((2, false)), "UPDATE t SET a = 1", MySql, true), Some((3, false)));
        assert_eq!(
            implicit_commit_question("ALTER TABLE", Some((2, false))).as_deref(),
            Some("ALTER TABLE commits by itself: it would commit the open transaction (2 writes) first.")
        );
        assert_eq!(
            implicit_commit_question("CREATE TABLE", Some((1, false))).as_deref(),
            Some("CREATE TABLE commits by itself: it would commit the open transaction (1 write) first.")
        );
        assert_eq!(
            implicit_commit_question("DROP TABLE", Some((0, true))).as_deref(),
            Some("DROP TABLE commits by itself: it would commit the open transaction (writes not counted) first.")
        );
        assert_eq!(implicit_commit_question("ALTER TABLE", None), None);
    }

    #[test]
    fn explain() {
        let analyze = Source::Explain { analyze: true };
        let plain = Source::Explain { analyze: false };
        assert_eq!(eval(RO, Postgres, plain, "DELETE FROM t"), Verdict::Allow, "a plan only");
        assert_eq!(refused(&eval(RO, Postgres, analyze, "DELETE FROM t")), Some(RefuseReason::ReadOnly));
        assert_eq!(refused(&eval(PLAIN, Postgres, analyze, "DELETE FROM t WHERE id = 1")), Some(RefuseReason::AnalyzeNeedsTxn));
        assert_eq!(
            eval_in(PLAIN, Postgres, in_txn(), analyze, "DELETE FROM t WHERE id = 1"),
            Verdict::Confirm(vec![Reason::AnalyzeRuns { verb: "DELETE".into() }])
        );
        assert_eq!(reasons(eval(CC, MySql, analyze, "UPDATE t SET a = 1 WHERE id = 2")), ["analyze runs"]);
        assert_eq!(eval(PLAIN, Postgres, analyze, "SELECT 1"), Verdict::Allow);
        assert_eq!(refused(&eval(PLAIN, Oracle, analyze, "SELECT 1 FROM dual")), Some(RefuseReason::AnalyzeUnavailable));
        assert_eq!(eval(PLAIN, Oracle, plain, "SELECT 1 FROM dual"), Verdict::Allow);
    }

    #[test]
    fn what_cannot_run_in_a_transaction_is_asked_about_and_refused_inside_one() {
        for (stmt, verb) in [("VACUUM t", "VACUUM"), ("CREATE DATABASE d", "CREATE DATABASE")] {
            assert_eq!(
                eval(CC, Postgres, Source::Typed, stmt),
                Verdict::Confirm(vec![Reason::ImplicitCommit { verb: verb.into(), engine: Postgres }]),
                "{stmt}"
            );
        }
        let v = eval_in(CC, Postgres, in_txn(), Source::Typed, "VACUUM t");
        assert_eq!(refused(&v), Some(RefuseReason::OutsideTransaction { verb: "VACUUM".into() }));
        if let Verdict::Refuse(r) = v {
            assert_eq!(r.message, "VACUUM can’t run inside a transaction, and one is open on nfs-prod. COMMIT or ROLLBACK first, then run it.");
            assert_eq!(r.statement, "VACUUM t");
        }
        // Opened earlier in the same script.
        assert!(refused(&eval(CC, Postgres, Source::Typed, "BEGIN; VACUUM t")).is_some());
        // Opened by Jnana's own BEGIN before a write: nothing of it runs.
        let v = eval(CC, Postgres, Source::Typed, "UPDATE t SET a = 1 WHERE id = 1; VACUUM t");
        let Verdict::Refuse(r) = v else { panic!("{v:?}") };
        let new = "VACUUM can’t run inside a transaction, and the statements before it open one on nfs-prod. Put a COMMIT before it, or run it on its own.";
        assert_eq!(r.message, new);
        // Chosen by the one open at that statement: the open one is committed
        // first, so committing it doesn't help.
        let v = eval_in(CC, Postgres, in_txn(), Source::Typed, "COMMIT; UPDATE t SET a = 1 WHERE id = 1; VACUUM t");
        let Verdict::Refuse(r) = v else { panic!("{v:?}") };
        assert_eq!(r.message, new);
        // PREPARE TRANSACTION leaves none open.
        assert_eq!(open_after(Some((1, false)), "PREPARE TRANSACTION 'x'", Postgres, true), None);
        assert!(refused(&eval_in(CC, Postgres, in_txn(), Source::Typed, "PREPARE TRANSACTION 'x'; VACUUM t")).is_none());
        // ALTER TYPE … ADD VALUE is the server's to refuse: PostgreSQL 12
        // runs it in a transaction, where it waits for COMMIT.
        let added = "ALTER TYPE mood ADD VALUE 'ok'";
        assert_eq!(eval_in(CC, Postgres, in_txn(), Source::Typed, added), Verdict::Allow);
        // Below PostgreSQL 12 it is refused there, and outside one it isn't.
        let script = ["UPDATE t SET a = 1".to_string(), added.to_string()];
        let r = refused_below_postgres_12(CC, idle(), Source::Typed, &script, NAME).expect("refused");
        assert!(matches!(r.reason, RefuseReason::OutsideTransaction { .. }) && r.statement == added, "{r:?}");
        assert!(refused_below_postgres_12(CC, idle(), Source::Typed, &script[1..], NAME).is_none());
        assert_eq!(open_after(Some((1, false)), added, Postgres, true).map(|(writes, _)| writes), Some(2));
        assert_eq!(open_after(None, "UPDATE t SET a = 1", Postgres, true), Some((1, false)));
        assert_eq!(open_after(None, "UPDATE t SET a = 1", Postgres, false), None);
        let script = ["UPDATE t SET a = 1".to_string(), "CREATE TABLE u (a int)".to_string()];
        assert_eq!(open_when_asked(None, &script, Engine::MySql, true, "CREATE TABLE"), Some((1, false)));
        // Up to the statement the question names, past one asked about less.
        let script = ["SET GLOBAL read_only = 0".to_string(), "UPDATE t SET a = 1".to_string(), "DROP TABLE x".to_string()];
        assert_eq!(open_when_asked(None, &script, Engine::MySql, true, "DROP TABLE"), Some((1, false)));
    }

    #[test]
    fn reason_order_dedup_and_refusals_first() {
        let script = "ALTER TABLE a ADD c int; DELETE FROM a; ALTER TABLE b ADD c int; UPDATE b SET c = 1";
        let v = eval(CC, MySql, Source::Typed, script);
        assert_eq!(
            v,
            Verdict::Confirm(vec![
                Reason::UnboundedWrite { verb: "DELETE".into(), table: Some("a".into()) },
                Reason::ImplicitCommit { verb: "ALTER TABLE".into(), engine: MySql },
            ])
        );
        // A refusal anywhere wins over every reason, and names its statement.
        let v = eval(mode(true, true), MySql, Source::Typed, "DELETE FROM a; SELECT 1; SET autocommit = 1");
        match v {
            Verdict::Refuse(r) => assert_eq!((r.reason, r.statement.as_str()), (RefuseReason::ReadOnly, "DELETE FROM a")),
            other => panic!("{other:?}"),
        }
        // Internal is never gated.
        assert_eq!(eval(RO, Postgres, Source::Internal, "DELETE FROM a"), Verdict::Allow);
    }

    #[test]
    fn refusal_copy() {
        let r = |reason| refuse(reason, "x", NAME).message;
        assert!(r(RefuseReason::ReadOnly).starts_with("nfs-prod is read-only. This statement writes"));
        assert_eq!(r(RefuseReason::ReadOnlySwitch), "nfs-prod is read-only. This statement would turn read-only mode off, so it was not run.");
        assert_eq!(r(RefuseReason::AutocommitSwitch), "In Jnana every edit waits for COMMIT. This statement would turn autocommit on for nfs-prod, so it was not run.");
        assert_eq!(r(RefuseReason::SessionLost), "nfs-prod lost its session. Reconnect to continue.");
        assert_eq!(format!("{}", refuse(RefuseReason::AnalyzeUnavailable, "x", NAME)), ANALYZE_UNAVAILABLE);
    }
}
