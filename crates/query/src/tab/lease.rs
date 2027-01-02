//! The tab's query connection: which one it holds (the session key), taking
//! one for a run or waiting in line when every one is busy, leaving the run
//! and the line, sending a run again, the tab's schema, Cancel's
//! availability and Reconnect.
//!
//! Not here: how the wait looks ([`super::waiting`]), the lost-session strip
//! ([`super::session_ui`]), the run itself ([`super::run`]), which
//! connection the tab is tied to (tab.rs).

use super::*;

/// What the user did that ended a tab's run along with the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// Closed the tab.
    TabClosed,
    /// Disconnected (or removed) its connection, which closes its tabs.
    Disconnected,
}

impl QueryTab {
    /// The query connection the tab holds on its connection (running on it,
    /// or pinned to it by a transaction or session state), if any.
    pub fn session_key(&self, cx: &App) -> Option<SessionKey> {
        let id = self.connection(cx)?;
        ConnectionRegistry::global(cx).read(cx).session_of(self.me).filter(|k| k.connection == id)
    }

    /// How the tab's own session writes literals (MySQL: its SQL mode);
    /// with none, as the server said at sign-in. Never another tab's.
    pub fn literal_style(&self, cx: &App) -> jnana_db::LiteralStyle {
        let Some(id) = self.connection(cx) else { return Default::default() };
        let own = self.own_session_key(cx);
        ConnectionRegistry::global(cx).read(cx).literal_style(id, own)
    }

    /// How the server reads this tab's text, by the same rule.
    pub fn server_settings(&self, cx: &App) -> Option<jnana_db::sql::ServerSettings> {
        let id = self.connection(cx)?;
        let own = self.own_session_key(cx);
        ConnectionRegistry::global(cx).read(cx).server_settings(id, own)
    }

    /// The session that is this tab's own: the one it holds, else the one
    /// its last run went to while no other tab holds it. The tab's bar, words,
    /// marks, Commit and Roll back belong to this one and no other: without
    /// it they offer nothing.
    pub fn own_session_key(&self, cx: &App) -> Option<SessionKey> {
        let id = self.connection(cx)?;
        if let Some(key) = self.session_key(cx) {
            return Some(key);
        }
        let connections = ConnectionRegistry::global(cx).read(cx);
        match self.last_session.filter(|k| k.connection == id) {
            Some(key) => connections.holder_of(key).is_none_or(|h| h == self.me).then_some(key),
            // A simulated connection (headless tests) has no pool to hold a
            // session from: its one session is the tab's.
            #[cfg(any(test, feature = "test-support"))]
            None if connections.is_simulated(id) => connections.primary(id).filter(|k| connections.holder_of(*k).is_none_or(|h| h == self.me)),
            None => None,
        }
    }

    /// Headless tests: `key` is the session this tab's last run went to.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_own_session_for_test(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        self.last_session = Some(key);
        cx.notify();
    }

    /// A query connection to read settings and names from (literal style,
    /// schema): the tab's own, else its connection's first open one. Never
    /// for anything about a transaction ([`Self::own_session_key`]).
    pub fn session_key_or_primary(&self, cx: &App) -> Option<SessionKey> {
        let id = self.connection(cx)?;
        let connections = ConnectionRegistry::global(cx).read(cx);
        self.session_key(cx)
            .or_else(|| self.last_session.filter(|k| k.connection == id && connections.user_session(*k).is_some()))
            .or_else(|| connections.primary(id))
    }

    /// A query connection of `id` for the tab's next run: the one it holds,
    /// else a free one (the one it used last when free). When every one is
    /// busy the run waits in line: this returns `None`, and `then` runs once
    /// a connection is granted (this then hands it that one). Cancel (Esc)
    /// leaves the line. `statement` (0-based) names the run in the panel.
    pub(super) fn lease_or_wait(
        &mut self,
        id: Uuid,
        statement: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Option<Lease> {
        if let Some((granted, lease)) = self.granted.take()
            && granted == id
        {
            return Some(lease);
        }
        if self.waiting.is_some() {
            return None;
        }
        let me = self.me;
        let title = self.title();
        let connections = ConnectionRegistry::global(cx);
        if let Some(lease) = connections.update(cx, |c, _| c.try_acquire(me, id, title.clone())) {
            return Some(lease);
        }
        let acquire = match connections.update(cx, |c, _| c.acquire(me, id, title)) {
            Ok(acquire) => acquire,
            Err(e) => {
                self.acquire_failed(e, cx);
                return None;
            }
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let granted = acquire.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.waiting = None;
                cx.emit(QueryTabEvent::WaitingChanged);
                cx.notify();
                // The tab moved to another connection meanwhile: the
                // connection goes back unused.
                if this.connection(cx) != Some(id) {
                    return;
                }
                match granted {
                    Ok(lease) => {
                        this.granted = Some((id, lease));
                        then(this, window, cx);
                        // Not taken (nothing to run after all): it goes back.
                        this.granted = None;
                    }
                    Err(e) => this.acquire_failed(e, cx),
                }
            });
        });
        // The panel's elapsed time.
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let waiting = this.update(cx, |this, cx| {
                    cx.notify();
                    this.waiting.is_some()
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        });
        self.waiting = Some(Waiting { connection: id, since: std::time::Instant::now(), statement, _task: task, _ticker: ticker });
        // The wait is the next thing to read.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.emit(QueryTabEvent::WaitingChanged);
        cx.notify();
        None
    }

    fn acquire_failed(&mut self, e: AcquireError, cx: &mut Context<Self>) {
        self.next_run_reason = None;
        match e {
            AcquireError::Open(e, by) => self.show_driver_problem("Couldn’t open a connection", by, e, None, cx),
            AcquireError::Closed => self.show_problem("Not connected", Some("Connect, then run again.".into()), cx),
        }
    }

    /// Cancel while the run waits for a connection: it leaves the line and
    /// nothing runs.
    pub fn end_wait(&mut self, cx: &mut Context<Self>) {
        if self.waiting.take().is_some() {
            // The run an agent's call asked for went with it.
            self.agent_table_run = None;
            self.next_run_reason = None;
            self.give_rows_keyboard_back_if_idle(cx);
            cx.emit(QueryTabEvent::WaitingChanged);
            cx.notify();
        }
    }

    /// The connection the tab's run waits for a query connection of.
    pub fn waiting_for(&self) -> Option<Uuid> {
        self.waiting.as_ref().map(|w| w.connection)
    }

    /// How long the tab's run has waited for a connection.
    pub fn waited(&self) -> Option<Duration> {
        self.waiting.as_ref().map(|w| w.since.elapsed())
    }

    /// True while a run of this tab is held waiting for its connection to
    /// come up: the user asked to run, the connection was `Connecting`, and
    /// the run is kept until it is `Connected` or `Failed`.
    ///
    /// Or while it stands in the queue for a busy query connection
    /// ([`Self::waiting_for`]): a run in either wait has sent nothing, and an
    /// agent told "done" for it would be told a write that is still to come
    /// had ended.
    ///
    /// `run_file` needs this because such a run is not
    /// [`Self::is_running`] — nothing is on the server yet — so without it
    /// a connect slower than its two seconds reads as a part that finished,
    /// and the agent is told nothing went wrong while the connect is still
    /// going (QA 24d). It reads false the moment the tab stops waiting,
    /// whichever way: connected, failed, left ([`Self::leave_run`]) or
    /// cancelled ([`Self::cancel_by`], which Esc reaches), so a run_file
    /// never waits on a connection the user has already abandoned.
    pub fn is_waiting_for_connection(&self) -> bool {
        self.pending.is_some() || self.waiting.is_some()
    }

    /// Drops the tab's run (cancelled, then it drains) and its wait for a
    /// connection: a run never continues on a connection the tab left. The
    /// user closed the tab.
    pub fn leave_run(&mut self, cx: &mut Context<Self>) {
        self.leave_run_for(Left::TabClosed, cx);
    }

    /// What the user did that cut a run of this tab short, if something did
    /// ([`Self::leave_run`]).
    pub fn left(&self) -> Option<Left> {
        self.left
    }

    /// [`Self::leave_run`], saying what the user did. The statement running
    /// is cancelled in the user's name. An agent's run is still listened to,
    /// so the agent can be told how the statement ended.
    pub fn leave_run_for(&mut self, why: Left, cx: &mut Context<Self>) {
        let cut = self.running.is_some() || self.waiting.is_some() || self.pending.is_some() || self.confirming.is_some() || self.append_outputs;
        if cut && self.left.is_none() {
            self.left = Some(why);
        }
        self.pending = None;
        self.explain_run = None;
        self.end_wait(cx);
        // A file run going on ends here: what it hadn't sent isn't.
        let running = self.running.is_some();
        if (running || self.append_outputs)
            && let Some(stop) = self.confirm_stop.take()
        {
            let (from, count) = stop.unsent(running);
            self.push_not_run_from(from, count, not_sent::Unsent::Stopped, cx);
        }
        self.append_outputs = false;
        self.stmt_offset = 0;
        if let Some(run) = self.running.as_mut()
            && let Some(handle) = run.handle.take()
        {
            // The drop cancels; Activity names who asked.
            handle.closed_by(CancelledBy::User);
            drop(handle);
            run.cancelling = true;
        }
        let listen = self.run_by.is_some() && !self.is_table_tab();
        if !listen && self.running.take().is_some() {
            // A table query dropped here sends no more: edits go on.
            self.results_ui.update(cx, |c, cx| c.read_done(cx));
            self.give_rows_keyboard_back_if_idle(cx);
            cx.emit(QueryTabEvent::RunningChanged);
            cx.notify();
        }
    }

    /// Sends `script` again as run `kind` (Run again; Reconnect and run
    /// again) on a query connection, waiting in line when all are busy.
    pub(super) fn launch_again(&mut self, script: String, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.hold_send(cx).is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else { return };
        if ConnectionRegistry::global(cx).read(cx).connection(id).is_none() {
            return;
        }
        let again = script.clone();
        let base = self.run_base;
        let Some(lease) = self.lease_or_wait(id, base, window, cx, move |this, window, cx| this.launch_again(again, kind, window, cx)) else {
            return;
        };
        let connection: Arc<UserSession> = (*lease).clone();
        self.last_session = Some(SessionKey::new(id, connection.id));
        // A table's query is written again as this session reads it.
        let script = match kind {
            RunKind::Table => self.results_ui.update(cx, |c, cx| c.for_session(script, cx)),
            _ => script,
        };
        if kind == RunKind::Table {
            self.set_table_query_sql(script.clone(), cx);
        }
        let row_limit = ConnectionRegistry::global(cx).read(cx).row_limit(cx);
        let total = jnana_db::sql::split_statements_in(&script, connection.engine(), connection.server_settings()).len();
        let req = RunRequest { names: self.last_run_names.clone(), ..self.run_request(cx) };
        self.launch(script, total, kind, base, connection, Some(lease), row_limit, req, window, cx);
    }

    /// Switches the schema of the tab's own query connection to `schema`
    /// (borrowing one first): the connection then stays with the tab, so
    /// its next runs use the schema and no other tab's connection changes.
    pub fn set_schema(&mut self, schema: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        // It is sent on a session of the tab's: none is taken for it while
        // the tab waits for one.
        if self.hold_send(cx).is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else { return };
        if ConnectionRegistry::global(cx).read(cx).connection(id).is_none() {
            return;
        }
        let again = schema.clone();
        let Some(lease) = self.lease_or_wait(id, None, window, cx, move |this, window, cx| this.set_schema(again, window, cx)) else {
            return;
        };
        self.last_session = Some(SessionKey::new(id, lease.id));
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_schema_on(lease, id, schema, cx));
    }

    /// A query connection of the tab's connection for work the tab starts
    /// on its own (paging, applying grid edits): resolves once one is free.
    pub(crate) fn acquire_for(tab: &Entity<Self>, cx: &mut App) -> Result<jnana_db::Acquire, AcquireError> {
        let this = tab.read(cx);
        let id = this.connection(cx).ok_or(AcquireError::Closed)?;
        let (me, title) = (this.me, this.title());
        ConnectionRegistry::global(cx).update(cx, |c, _| c.acquire(me, id, title))
    }

    /// Why Cancel can't stop this tab's statements (from the connection's
    /// published capabilities); `None` when it can.
    pub fn cancel_unavailable(&self, cx: &App) -> Option<CancelUnavailable> {
        let id = self.connection(cx)?;
        match &ConnectionRegistry::global(cx).read(cx).capabilities(id)?.cancel {
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { .. }) => None,
            CancelPath::Unavailable(u) => Some(u.clone()),
            _ => None,
        }
    }

    /// Reopens the session after it was lost (through Connections, which
    /// owns sessions); with `run_again`, then sends the statements of the
    /// failed run again. Nothing re-runs without this click.
    pub(super) fn reconnect(&mut self, run_again: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.awaiting_reconnect.is_some() || self.running.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else { return };
        self.not_run_asked = false;
        // The connection is fine and holds no lost session of this tab's (the
        // pool closed it): there is nothing for the connection to reconnect,
        // so the tab opens its own.
        let connections = ConnectionRegistry::global(cx).read(cx);
        let held_lost = self.own_session_key(cx).and_then(|key| connections.user_session(key)).is_some_and(|s| s.snapshot().link == jnana_db::Link::Lost);
        if self.session_is_lost() && connections.status(id) == ConnStatus::Connected && !connections.has_lost_session(id) && !held_lost && !connections.reconnect_asks_first(id) {
            return self.open_own_session(id, run_again, window, cx);
        }
        // Where the window asks first, nothing is under way to wait for (and
        // nothing is run again by itself after the answer).
        if !ConnectionRegistry::global(cx).read(cx).reconnect_asks_first(id) {
            self.awaiting_reconnect = Some(session_ui::AwaitReconnect { run_again, own: false, queued: false, edits: false });
        }
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.reconnect(id, jnana_connections::Asked::ByPerson, cx));
        cx.notify();
    }
}
