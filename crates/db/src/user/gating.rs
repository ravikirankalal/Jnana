//! This session as the gate sees it: the mode a run is judged in (profile,
//! Confirm commits as set now, the agent's access), who the runner is and
//! how the agent's session is tagged, the server's read-only state for the
//! agent, and [`UserSession::gated_run`], the one entry of every gated run.
//!
//! Not here: the gate's rules and verdicts (`gate.rs`), sending the
//! statements once approved (the pipeline in `user.rs`), confirmation
//! tokens ([`crate::session`]).

use super::*;

impl UserSession {
    pub(super) fn mode(&self) -> gate::Mode {
        let mut mode = gate::Mode::of(self.profile());
        // As set now (the terminal's Autocommit checkbox), not as connected;
        // an agent's run with its Autocommit off always confirms.
        mode.confirm_commits = self.confirms_now();
        mode.read_only |= self.agent_read_only();
        mode
    }

    /// Confirm commits for the statements sent next: the connection's as
    /// set now, or on for an agent's run with its Autocommit off.
    pub(super) fn confirms_now(&self) -> bool {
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
    pub(super) fn agent_read_only(&self) -> bool {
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
        // Never behind an answer still outstanding; stopped, the run sends
        // nothing either.
        if self.answered().await != super::Waited::Ready {
            return;
        }
        let backend = self.backend();
        let started = Instant::now();
        let mut sink = crate::stream::Sink::collect(0);
        let status = match backend.execute_own(sql, &mut sink).await {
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
    pub(super) fn waits_for_reconnect(&self) -> bool {
        self.profile().reconnect == ReconnectMode::Manual && !self.actor.usable() && self.snapshot().link != Link::Closed
    }

    /// The one entry of every gated run, for this session: reads the session
    /// as the gate sees it, checks the caller's epoch, asks
    /// [`gate::evaluate`], and checks or issues the confirmation token
    /// (this session's `TokenBook`).
    pub(crate) async fn gated_run(&self, source: gate::Source, statements: &[String], req: RunRequest) -> Result<Epoch, GateStop> {
        let name = self.profile().display_name();
        let first = statements.first().map(String::as_str).unwrap_or_default();
        let mut state = self.actor.gate_state();
        state.settings = self.server_settings();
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
        // Under the run lock, which a COMMIT, a Roll back and the idle
        // rollback take too: none of them can come between this and the send.
        if gate::txn_gone(req.needs_txn, &state, |txn| self.actor.committed(txn)) {
            return Err(self.refused(gate::refuse(RefuseReason::TxnGone, first, &name)));
        }
        if source != gate::Source::Internal {
            if self.agent_must_wait() {
                return Err(self.refused(gate::refuse(RefuseReason::AgentWaits, first, &name)));
            }
            self.sync_server_read_only().await;
        }
        let mode = self.mode();
        // "PostgreSQL 11.22": the major version is the first number.
        let below_12 = self.engine() == Engine::Postgres
            && self.server_info().version.split_whitespace().find_map(|word| word.split('.').next()?.parse::<u32>().ok()).is_some_and(|major| major < 12);
        if below_12
            && let Some(r) = gate::refused_below_postgres_12(mode, state, source, statements, &name)
        {
            return Err(self.refused(r));
        }
        match gate::evaluate(mode, self.engine(), gate::prefs(), state, source, statements, &name) {
            // Where the session may only read, a read by its words has to be
            // one the server holds to.
            gate::Verdict::Allow if mode.read_only && matches!(source, gate::Source::Typed | gate::Source::Generated | gate::Source::Explain { analyze: true }) => {
                match self.shared.unproven_reads(statements, self.current_schema().as_deref()).await.into_iter().next() {
                    Some(hidden) => Err(self.refused_unproven(hidden, &name)),
                    None => Ok(state.epoch),
                }
            }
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

    /// A statement that reads by its words and can't be proven to, refused
    /// with why.
    fn refused_unproven(&self, hidden: crate::unproven::HiddenWrite, name: &str) -> GateStop {
        let only_agent = self.agent_read_only() && !self.profile().read_only;
        let lead = match self.agent.as_ref().filter(|_| only_agent) {
            Some(agent) => agent.read_only_message(),
            None => format!("{name} is read-only, and this statement can’t be proven to only read."),
        };
        let r = Refusal { reason: RefuseReason::ReadOnly, statement: hidden.statement, message: format!("{lead} {}", hidden.why) };
        self.tracer.record(Origin::User, &r.statement, Instant::now(), Err(r.message.clone()));
        GateStop::Refused(r)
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
}
