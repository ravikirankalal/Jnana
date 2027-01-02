//! What one server session holds and reads of itself: its autocommit
//! setting, the warnings, notices and DBMS_OUTPUT its last statement
//! raised, a terminal's NLS formats, the current schema, the server's
//! transaction check, and the one-off reads on the backend that Activity
//! logs as Internal.
//!
//! Not here: sending the user's statements (the pipeline in `user.rs`), the
//! link and reconnect ([`super::link`]), the agent's read-only state
//! ([`super::gating`]).

use super::outstanding::no_answer;
use super::*;

/// A schema switch that ended with the server still owing an answer:
/// [`UserSession::settle_schema`] reads what came of it.
#[derive(Debug)]
pub struct SchemaOwed(String);

impl std::fmt::Display for SchemaOwed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SchemaOwed {}

impl UserSession {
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
    pub(super) async fn follow_confirm_commits(&self) {
        if self.engine() != Engine::MySql || !self.engine().capabilities().confirm_commits_turns_autocommit_off || self.autocommit_on.lock().is_some() {
            return;
        }
        let want_off = self.confirms_now();
        if self.confirm_applied.load(Ordering::Relaxed) == want_off || self.snapshot().txn.is_some() || !self.actor.usable() {
            return;
        }
        let sql = if want_off { "SET SESSION autocommit = 0" } else { "SET SESSION autocommit = 1" };
        let started = Instant::now();
        let status = match self.own_exec(sql, 1).await.map(|(done, _)| done) {
            Some(Ok(Exec::Affected(_) | Exec::Rows)) => {
                self.confirm_applied.store(want_off, Ordering::Relaxed);
                Ok("done".to_string())
            }
            Some(Ok(Exec::Error(e))) => Err(e),
            Some(Err(e)) => Err(format!("{e:#}")),
            None => Err(no_answer()),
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
    pub(super) async fn enable_tab_output_on(&self, backend: &crate::SessionBackend) -> bool {
        if self.id.is_terminal() || self.engine() != Engine::Oracle || self.output_off_by_user.load(Ordering::Relaxed) {
            return false;
        }
        const SQL: &str = "BEGIN DBMS_OUTPUT.ENABLE(NULL); END;";
        let started = Instant::now();
        let mut sink = stream::Sink::collect(0);
        let status = match backend.execute_own(SQL, &mut sink).await {
            Ok(crate::Exec::Error(e)) => Err(e),
            Ok(_) => Ok("enabled".to_string()),
            Err(e) => Err(format!("{e:#}")),
        };
        let on = status.is_ok();
        self.trace(Origin::Internal, SQL, started, status);
        on
    }

    // -----------------------------------------------------------------------
    // Schema
    // -----------------------------------------------------------------------

    /// Makes `schema` the session's current schema with
    /// [`UserSession::schema_switch_sql`], logged as Internal activity, then
    /// reads the current schema back. Waits for a running statement first.
    /// The connection then stays pinned to the tab holding it (its schema
    /// is no longer the others').
    ///
    /// A switch the server doesn't answer within [`limits::SESSION_STEP`]
    /// ends with an error and keeps the connection, and its transaction: the
    /// statement is still at the server ([`super::outstanding`]), nothing
    /// more is sent until it is answered, and [`UserSession::settle_schema`]
    /// reads what came of it.
    pub async fn set_current_schema(&self, schema: &str) -> Result<()> {
        self.switch_schema(schema, true).await
    }

    /// After a switch ended with an error: waits for any answer still
    /// outstanding, then reads which schema the session really has.
    pub async fn settle_schema(&self) {
        // However the wait ends, what follows looks for itself.
        let _ = self.answered().await;
        let _lock = self.run_lock.lock().await;
        let _ = self.refresh_current_schema().await;
    }

    /// [`UserSession::set_current_schema`] for the connection's own choice
    /// (the database picked when connecting): it pins nothing.
    pub async fn set_default_schema(&self, schema: &str) -> Result<()> {
        self.switch_schema(schema, false).await
    }

    async fn switch_schema(&self, schema: &str, pin: bool) -> Result<()> {
        let _lock = self.run_lock.lock().await;
        // A lost session is brought back first, under the reconnect's own
        // limit: the switch's limit is for the switch.
        self.notice_cut();
        if !self.actor.usable() && self.profile().reconnect == ReconnectMode::Automatic {
            let said = self.recover().await;
            if !self.actor.usable() {
                anyhow::bail!(said);
            }
        }
        let stmt = self.schema_switch_sql(schema);
        // Built from the user's pick: generated SQL, through the gate (a
        // refusal is the error).
        if let Err(stop) = self.gated_run(gate::Source::Generated, std::slice::from_ref(&stmt), RunRequest::of(gate::Who::Jnana(None))).await {
            return match stop {
                GateStop::Refused(r) => Err(r.into()),
                GateStop::Confirm(_) => Err(anyhow::anyhow!("Switching the schema needs a confirmation, so it was not run.")),
            };
        }
        if self.read_unanswered() {
            anyhow::bail!("The server hasn’t answered an earlier statement yet, so the schema is not switched.");
        }
        // The connection then differs from the others in the pool: it stays
        // with the tab that switched it.
        let pinned = pin.then(|| safety::session_pin(&stmt)).flatten();
        let Some(me) = self.shared.session(self.id) else { anyhow::bail!(SESSION_LOST) };
        // A task of its own, so that a wait given up on leaves the statement
        // to finish rather than cut off with the connection half read.
        let (sql, reason) = (stmt.clone(), pinned.clone());
        let mut run = crate::runtime().spawn(async move {
            let result = me.run_one(&sql, 0, Origin::Internal, gate::Source::Generated).await;
            if let Some(reason) = reason
                && !matches!(result.outcome, Outcome::Error(_) | Outcome::Unknown(_))
            {
                me.actor.pin_state(reason);
            }
            result
        });
        let Ok(result) = tokio::time::timeout(limits::SESSION_STEP.get(), &mut run).await else {
            // It may still take effect.
            if let Some(reason) = pinned {
                self.actor.pin_state(reason);
            }
            self.tracer.record(Origin::Internal, &stmt, Instant::now(), Err(no_answer()));
            let kept = if self.in_transaction() { "The connection and its open transaction are kept." } else { "The connection is kept." };
            self.keep_waiting_for(&stmt, run, |_| true);
            return Err(anyhow::Error::new(SchemaOwed(format!(
                "The server didn’t answer within {} s, so the schema is not switched yet. It switches if the server still answers. {kept}",
                limits::SESSION_STEP.get().as_secs()
            ))));
        };
        if let Outcome::Error(e) | Outcome::Unknown(e) = result?.outcome {
            return Err(anyhow::anyhow!(e));
        }
        let _ = self.refresh_current_schema().await;
        if self.read_unanswered() {
            let said = "The schema was switched, but the server hasn’t answered when asked which it is now: the one shown may be out of date.";
            return Err(anyhow::Error::new(SchemaOwed(said.into())));
        }
        Ok(())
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
        let result = match self.own_exec(sql, 1).await {
            Some((Ok(Exec::Rows), sink)) => {
                let rs = sink.into_result_set();
                Ok((0..rs.columns.len()).map(|i| rs.cell(0, i).map(str::to_string)).collect::<Vec<_>>())
            }
            Some((Ok(Exec::Affected(_)), _)) => Err("no rows".to_string()),
            Some((Ok(Exec::Error(e)), _)) => Err(e),
            Some((Err(e), _)) => Err(format!("{e:#}")),
            None => Err(no_answer()),
        };
        let status = result.as_ref().map(|_| "1 row".to_string()).map_err(Clone::clone);
        self.tracer.record(Origin::Internal, sql, started, status);
        result.map_err(|e| anyhow::anyhow!(e))
    }

    /// MySQL, MariaDB: whether a transaction is open on this session, by the
    /// status of the server's last OK or EOF packet. An error packet carries
    /// none; `after_error`, the flags are those of the ping every failure is
    /// followed by (a ping leaves the diagnostics the person reads next:
    /// `SHOW WARNINGS`, `ROW_COUNT()`). A proxy may answer a ping itself, so
    /// "none open" then, a big claim, is confirmed with a diagnostics
    /// statement, which leaves them too. `None` when it couldn't be told.
    pub(super) async fn server_flag(&self, after_error: bool) -> Option<bool> {
        const CONFIRM: &str = "SHOW COUNT(*) ERRORS";
        if !self.actor.usable() {
            return None;
        }
        let flag = self.last_flag().await;
        if !after_error || flag == Some(true) {
            return flag;
        }
        let started = Instant::now();
        let answer = match self.own_exec(CONFIRM, 1).await {
            Some((Ok(Exec::Error(e)), _)) => Err(e),
            Some((Ok(_), _)) => Ok("done".to_string()),
            Some((Err(e), _)) => Err(format!("{e:#}")),
            None => Err(no_answer()),
        };
        let answered = answer.is_ok();
        self.tracer.record(Origin::Internal, CONFIRM, started, answer);
        if answered { self.last_flag().await } else { None }
    }

    /// What the last OK or EOF packet said of a transaction. `None` while a
    /// ping is unanswered: it holds the driver, and no Stop would end a wait
    /// for it.
    async fn last_flag(&self) -> Option<bool> {
        if self.read_unanswered() {
            return None;
        }
        match &*self.backend() {
            SessionBackend::MySql(b) => b.in_transaction().await,
            _ => None,
        }
    }

    /// Asks the server whether a transaction is open on this session, and
    /// whether it wrote (phase 14n), with [`session::ServerTxn::query`] on
    /// the same connection. Sent straight to the backend: it is never
    /// logged, so it shows in neither History nor Activity. `None` when it
    /// could not tell, or the engine has no check an ordinary user may run
    /// (MySQL); on MySQL/MariaDB a failure turns the check off for this
    /// session (written to the log, never shown as the statement's output).
    pub(super) async fn server_txn(&self) -> Option<session::ServerTxn> {
        self.asked_txn().await.map(|(txn, _)| txn)
    }

    /// Oracle: the id of the session's transaction, which stays the same for
    /// as long as it is open. `Some(None)`: none is open; `None`: it could
    /// not be asked.
    pub(super) async fn local_txn_id(&self) -> Option<Option<String>> {
        self.asked_txn().await.map(|(_, id)| id)
    }

    /// [`Self::server_txn`], with the answer's own cell.
    async fn asked_txn(&self) -> Option<(session::ServerTxn, Option<String>)> {
        if self.txn_check_off.load(Ordering::Relaxed) || !self.actor.usable() {
            return None;
        }
        let engine = self.engine();
        let query = session::ServerTxn::query(engine, &self.server_info().version)?;
        let started = Instant::now();
        let waiting = self.read_unanswered();
        let Some((answer, sink)) = self.own_exec(query, 1).await else {
            // Otherwise unlisted: listed when it went unanswered.
            if !waiting {
                self.tracer.record(Origin::Internal, query, started, Err(no_answer()));
            }
            return None;
        };
        match answer {
            Ok(Exec::Rows) => {
                let rs = sink.into_result_set();
                let cell = rs.cell(0, 0).map(str::to_string);
                Some((session::ServerTxn::read(engine, cell.as_deref()), cell))
            }
            // PostgreSQL in an aborted transaction block refuses it with
            // 25P02 ("commands ignored until end of transaction block"):
            // that is the answer (the protocol's status `E`).
            Ok(Exec::Error(e))
                if engine == Engine::Postgres
                    && crate::DbError::parse(engine, &e).sqlstate.as_deref() == Some("25P02") =>
            {
                Some((session::ServerTxn::Aborted, None))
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
    pub(super) async fn statement_notices(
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
                    && !self.read_unanswered()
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
    pub(super) async fn session_rows(&self, sql: &str) -> Result<crate::ResultSet> {
        let started = Instant::now();
        let result = match self.own_exec(sql, usize::MAX).await {
            Some((Ok(Exec::Rows), sink)) => Ok(sink.into_result_set()),
            Some((Ok(Exec::Affected(_)), _)) => Err("no rows".to_string()),
            Some((Ok(Exec::Error(e)), _)) => Err(e),
            Some((Err(e), _)) => Err(format!("{e:#}")),
            None => Err(no_answer()),
        };
        let status = result.as_ref().map(|rs| format!("{} rows", rs.row_count())).map_err(Clone::clone);
        self.tracer.record(Origin::Internal, sql, started, status);
        result.map_err(|e| anyhow::anyhow!(e))
    }
}
