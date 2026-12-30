//! Starting a run on a user session: the owned-run machinery (wait for the
//! run lock, run to the end, never aborted) and every `start_*` entry that
//! hands a script, statement, console step or plan to it.
//!
//! Not here: what a run does once started (the pipeline in `user.rs`), the
//! gate's decisions ([`super::gating`]), commit and rollback
//! ([`super::transactions`]).

use super::*;

impl UserSession {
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
        let clock = crate::RunClock::default();
        clock.mark(|m| m.queued = Some(std::time::Instant::now()));
        let task_clock = clock.clone();
        let me = self.clone();
        // The run keeps the connection busy (out of the pool) until it ends.
        self.shared.pool_step(|c| {
            c.use_started(self.id);
            Vec::new()
        });
        let in_use = InUse(self.clone());
        let done = RunDone::new(rx, clock);
        let fault = done.fault();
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
            task_clock.mark(|m| m.locked = Some(std::time::Instant::now()));
            let ran = crate::contained("running this statement", Box::pin(RUN.scope(shared.clone(), work(me.clone())))).await;
            let out = match ran {
                Ok(out) => out,
                Err(said) => {
                    // Its connection may be half way through an answer: set
                    // aside, and the run ends with the words.
                    let _ = fault.set(said.clone().into());
                    let end = crate::session::SessionEnd::SetAside(Some(said.clone()));
                    me.set_aside(said, end);
                    shared.finish();
                    return;
                }
            };
            task_clock.mark(|m| m.worked = Some(std::time::Instant::now()));
            shared.finish();
            // The pool settles the run (not busy; pinned when it left state
            // on the connection) before the caller hears it ended, so what
            // the caller does next sees the connection as the run left it.
            drop(guard);
            drop(in_use);
            task_clock.mark(|m| m.replied = Some(std::time::Instant::now()));
            let _ = tx.send(out);
        });
        (handle, done)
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
            let budget = crate::ResultBudget::default();
            let run = RUN_SOURCE.scope(file, RUN_NAMES.scope(names, s.stream_as(gate::Source::Typed, &script, row_limit, budget, req, tx)));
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
        self.start_unrecorded_stream(script, row_limit, crate::ResultBudget::default(), req, tx)
    }

    /// [`UserSession::start_streaming_unrecorded`] for a query whose rows are
    /// written to a file as they come: every row, each value whole up to what
    /// one cell holds, with no total, since none are kept.
    pub fn start_export(
        self: &Arc<Self>,
        query: &str,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> (RunHandle, RunDone<Gated<()>>) {
        self.start_unrecorded_stream(query, usize::MAX, crate::ResultBudget::per_value(), req, tx)
    }

    fn start_unrecorded_stream(
        self: &Arc<Self>,
        script: &str,
        row_limit: usize,
        budget: crate::ResultBudget,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> (RunHandle, RunDone<Gated<()>>) {
        let script = script.to_string();
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            let run = UNRECORDED.scope((), s.stream_as(gate::Source::Generated, &script, row_limit, budget, req, tx));
            crate::as_run_of(agent, tab, run).await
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
            let run = UNRECORDED.scope((), s.script_as(gate::Source::Generated, &script, row_limit, req));
            crate::as_run_of(agent, tab, run).await
        })
    }

    /// The count "Load all" reads before it fetches: Jnana's own statement
    /// (Activity says so, History doesn't have it), checked by the gate like
    /// the page it counts for.
    pub fn start_count(self: &Arc<Self>, sql: &str, req: RunRequest) -> (RunHandle, RunDone<Gated<StatementResult>>) {
        let sql = sql.to_string();
        let (agent, tab) = (req.agent.clone(), req.tab);
        self.start_owned(move |s| async move {
            let run = async {
                let statements = vec![sql];
                let approved = match s.gated_run(gate::Source::Generated, &statements, req).await {
                    Ok(epoch) => epoch,
                    Err(stop) => return stop.into_gated(),
                };
                let count = s.run_stmt_all(Stmt::from(statements[0].as_str()), 1, Origin::Internal, gate::Source::Generated);
                Gated::Ran(APPROVED.scope(approved, count).await.0)
            };
            crate::as_run_of(agent, tab, run).await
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
    pub(super) fn run_may_send() -> bool {
        RUN.try_with(|r| r.may_send()).unwrap_or(true)
    }
}
