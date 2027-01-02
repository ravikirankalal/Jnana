//! The terminal's own session: where its link stands, opening it (and the
//! connect deadline), closing it, and which session a run attaches to.
//!
//! Not here: what the connection registry tells the tab (`registry.rs`),
//! the offline prompt and its words (`offline.rs`), agent attach rules
//! (`last_agent.rs`), and running statements on the session (`run.rs`).

use super::*;

impl TerminalTab {
    /// The terminal's session, while it is open.
    pub fn session(&self) -> Option<&Arc<UserSession>> {
        match &self.link {
            Link::Open { session, .. } => Some(&**session),
            _ => None,
        }
    }

    /// Whether the terminal's session was found lost (the server ended
    /// it, the network dropped): it is kept (its pid, what it held) but
    /// isn't open; nothing runs on it.
    pub fn session_lost(&self) -> bool {
        matches!(&self.link, Link::Open { session, .. } if session.snapshot().link == jnana_db::Link::Lost)
    }

    /// When the terminal's session was lost, while it is lost (board CS:
    /// the status bar's "Terminal 1: Session lost · 1 min ago"); None once
    /// it is open again, reopened or closed. Stamped by the registry event
    /// that reports the loss, whether or not the tab is on screen.
    pub fn lost_since(&self) -> Option<Instant> {
        if !self.session_lost() {
            self.lost_since.set(None);
            return None;
        }
        let since = self.lost_since.get().unwrap_or_else(Instant::now);
        self.lost_since.set(Some(since));
        Some(since)
    }

    /// Whether the terminal's session is being reconnected (by the
    /// connection's reconnect of its lost sessions): not Connected until
    /// it is back (board CS, row 7).
    pub fn session_reconnecting(&self) -> bool {
        matches!(&self.link, Link::Open { session, .. } if session.snapshot().link == jnana_db::Link::Reconnecting)
    }

    /// Where the terminal's own connection is, for the app and tests.
    /// `session().is_some()` is not "connected": a lost session is still
    /// there. Use this.
    pub fn link_state(&self) -> LinkState {
        #[cfg(feature = "test-support")]
        if let Some(forced) = &self.forced_link {
            return forced.clone();
        }
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return LinkState::Open;
        }
        let reconnecting = self.session_reconnecting();
        if !reconnecting {
            self.reconnecting_since.set(None);
        }
        // Keeps lost_since with the session (set when first seen lost).
        self.lost_since();
        match &self.link {
            Link::Open { .. } if self.session_lost() => LinkState::Lost,
            // Board CS row 7: its session is being reconnected; never Open
            // (agents hear "reconnecting").
            Link::Open { .. } if reconnecting => {
                let since = self.reconnecting_since.get().unwrap_or_else(Instant::now);
                self.reconnecting_since.set(Some(since));
                LinkState::Connecting { since }
            }
            Link::Open { .. } => LinkState::Open,
            Link::Waiting | Link::Opening(_) => LinkState::Connecting { since: self.connect_since.unwrap_or_else(Instant::now) },
            Link::Closed => LinkState::Closed,
            Link::Failed(m) => LinkState::Failed(m.clone()),
        }
    }

    /// Headless tests: `link_state()` answers `state` while it is Some
    /// (ahead of a simulated run's Open). It changes nothing else.
    #[cfg(feature = "test-support")]
    pub fn force_link_state_for_test(&mut self, state: Option<LinkState>) {
        self.forced_link = state;
    }

    /// Its key in the registry ("T1" on the connection).
    pub fn session_key(&self) -> Option<SessionKey> {
        #[cfg(feature = "test-support")]
        if let Some(key) = self.forced_key {
            return Some(key);
        }
        self.session().map(|s| SessionKey::new(self.connection, s.id))
    }

    /// Headless tests: a simulated terminal has no session; this one's
    /// events are then its own.
    #[cfg(feature = "test-support")]
    pub fn force_session_key_for_test(&mut self, key: SessionKey) {
        self.forced_key = Some(key);
    }

    /// Whether the terminal's connection is opening (or waits for its
    /// connection to connect first).
    pub fn is_opening(&self) -> bool {
        matches!(self.link, Link::Waiting | Link::Opening(_))
    }

    /// The muted line under the connecting state while the connection
    /// waits for the saved passwords from the keychain
    /// ([`jnana_connections::KEYCHAIN_WAIT`]). The registry clears the wait
    /// before its next status change, which redraws the tab without it.
    pub fn keychain_wait(&self, cx: &App) -> Option<&'static str> {
        let waits = ConnectionRegistry::global(cx).read(cx).waits_for_keychain(self.connection);
        keychain_line(waits, self.session().is_some(), self.held)
    }

    /// Why the terminal's connection didn't open.
    pub fn open_error(&self) -> Option<&str> {
        match &self.link {
            Link::Failed(m) => Some(m),
            _ => None,
        }
    }

    /// Opens the terminal's connection when it isn't open or opening:
    /// connects the connection first when it isn't connected.
    pub(super) fn ensure_open(&mut self, cx: &mut Context<Self>) {
        if self.held || !matches!(self.link, Link::Closed | Link::Waiting) {
            return;
        }
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return;
        }
        // Agent truth (18 Dec): one clock per connect attempt. A run
        // waiting for the connection calls this every poll; only an attempt
        // that starts here (from Closed) starts the clock, so
        // CONNECT_TIMEOUT ends the wait (it restarted every 50 ms, and a
        // run waited with no end).
        let fresh = matches!(self.link, Link::Closed);
        if fresh {
            self.connect_timed_out = false;
        }
        let registry = ConnectionRegistry::global(cx);
        let Some(conn) = registry.read(cx).connection(self.connection) else {
            if matches!(registry.read(cx).status(self.connection), ConnStatus::Idle | ConnStatus::Failed(_)) {
                let id = self.connection;
                registry.update(cx, |r, cx| r.connect(id, jnana_connections::Asked::ByItself, cx));
            }
            self.link = Link::Waiting;
            self.watch_connect(fresh, cx);
            if fresh {
                cx.notify();
            }
            return;
        };
        let who = jnana_connections::borrower(cx.entity_id());
        let defaults = self.session_defaults();
        let target = registry.read(cx).profile(self.connection).map(|p| format!("{}:{}/{}", p.host, p.port, p.database)).unwrap_or_default();
        let agent = self.agent.clone();
        // Its rows carry the agent's registered name (Qa31Bot) from the
        // first, not its program's.
        let display = self.identity.agent.as_ref().map(|i| i.name.to_string());
        let open = jnana_ui::on_tokio(cx, async move { conn.open_terminal_for(who, &defaults, agent, display.as_deref()).await });
        let task = cx.spawn(async move |this, cx| {
            let opened = open.await;
            _ = this.update(cx, |this, cx| {
                match opened {
                    Ok(session) => {
                        let info = session.server_info();
                        this.console.set_server_version(&info.version);
                        // Oracle's _USER and _CONNECT_IDENTIFIER ("Set by
                        // Jnana" in the settings).
                        this.console.set_session_names(&info.current_user, &target);
                        this.link = Link::Open { session, seen: false };
                        this.link_opened();
                    }
                    Err(e) => this.fail_link(e.to_string()),
                }
                cx.emit(TerminalEvent::StateChanged);
                cx.notify();
            });
        });
        self.link = Link::Opening(task);
        self.watch_connect(fresh, cx);
        cx.notify();
    }

    /// Starts the clock on a connect when `fresh` (or none runs) and the
    /// watch over it: a connection that is connected while the terminal
    /// still waits opens the terminal (a missed status event), and a
    /// connect past [`CONNECT_TIMEOUT`] fails with its reason, so a run
    /// waiting on it ends and focus, a run or `open_now` tries again.
    /// Waiting, then opening, is one attempt on one clock.
    pub(super) fn watch_connect(&mut self, fresh: bool, cx: &mut Context<Self>) {
        if fresh || self.connect_since.is_none() {
            self.connect_since = Some(Instant::now());
        }
        if self.connect_watch.is_some() {
            return;
        }
        self.connect_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CONNECT_TICK).await;
                let go_on = this.update(cx, |t, cx| t.check_connect(cx)).unwrap_or(false);
                if !go_on {
                    break;
                }
            }
            _ = this.update(cx, |t, _| t.connect_watch = None);
        }));
    }

    /// One look at a connect in progress; whether to keep watching.
    pub(super) fn check_connect(&mut self, cx: &mut Context<Self>) -> bool {
        let waiting = matches!(self.link, Link::Waiting);
        if !waiting && !matches!(self.link, Link::Opening(_)) {
            self.connect_since = None;
            return false;
        }
        let (keychain, connected, registry_connecting) = {
            let registry = ConnectionRegistry::global(cx).read(cx);
            (registry.waits_for_keychain(self.connection), registry.connection(self.connection).is_some(), registry.status(self.connection) == ConnStatus::Connecting)
        };
        // QA Run 12 (3): one deadline. While the connection itself is
        // connecting, its own connect (and its timeout) decides: the
        // terminal fails when it fails (on_registry), so the switcher, the
        // status bar and the terminal change together. The terminal's own
        // clock covers only opening its own session.
        if waiting && registry_connecting {
            self.connect_since = Some(Instant::now());
            return true;
        }
        // The keychain prompt waits for the user: no deadline until it's
        // answered.
        if keychain {
            self.connect_since = Some(Instant::now());
            return true;
        }
        if waiting && connected {
            self.ensure_open(cx);
            return true;
        }
        let since = *self.connect_since.get_or_insert_with(Instant::now);
        if since.elapsed() < CONNECT_TIMEOUT {
            return true;
        }
        let name = self.connection_name(cx);
        let message = connect_timeout_text(&name, waiting, CONNECT_TIMEOUT);
        log::warn!("terminal on {name}: {message}");
        // Dropping the opening task drops its result too (a session that
        // opens late is closed).
        self.fail_link(message);
        self.connect_since = None;
        // A run waiting on it ends now, saying so (run_session).
        self.connect_timed_out = true;
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
        false
    }

    /// What the terminal's session is set up with when it opens: the
    /// defaults it started with, and its NLS formats as they are now (a
    /// restored terminal keeps a typed ALTER SESSION SET NLS_…).
    pub(super) fn session_defaults(&self) -> ConsoleDefaults {
        let mut defaults = self.console.defaults().clone();
        let settings = self.console.settings();
        if !settings.nls_date_format.is_empty() {
            defaults.nls_date_format = settings.nls_date_format.clone();
        }
        if !settings.nls_timestamp_format.is_empty() {
            defaults.nls_timestamp_format = settings.nls_timestamp_format.clone();
        }
        defaults
    }

    /// Closes the terminal's connection (rolling back an open transaction):
    /// the tab is closing. The saved blocks are forgotten too unless `keep`.
    pub fn close(&mut self, keep: bool, cx: &mut Context<Self>) {
        if let Some(r) = self.running.take() {
            drop(r);
        }
        self.link = Link::Closed;
        self.held = true;
        if keep {
            // Closing (the window, the app): written before it goes.
            self.write_saved(true, cx);
        } else {
            self.forget(cx);
        }
    }

    /// The session a run uses: ready, still opening (wait), or why not.
    pub(super) fn run_session(&mut self, cx: &mut Context<Self>) -> Attach {
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return Attach::Simulated;
        }
        // Agent truth (18 Dec): a session found lost is not open. Nothing
        // is sent on it and nothing retries from a run: Try again (or an
        // agent's reconnect) opens a new one.
        if self.session_lost() {
            return Attach::Failed(self.not_connected_attach(cx).unwrap_or_else(|| format!("{}: the terminal’s session was lost.", offline::NOT_CONNECTED)));
        }
        // The connect this run waited on ran out of time: it ends now,
        // saying how long and why, and nothing was sent.
        if self.connect_timed_out && matches!(self.link, Link::Failed(_)) {
            let name = self.connection_name(cx);
            let text = match ConnectionRegistry::global(cx).read(cx).status(self.connection) {
                // The connection's own connect failed (or ran out of time).
                ConnStatus::Failed(m) => format!("{}: couldn’t connect to {name}: {}. Nothing was sent.", offline::NOT_CONNECTED, m.lines().next().unwrap_or("").trim().trim_end_matches('.')),
                ConnStatus::Connecting => format!("{}: couldn’t connect to {name} within {} s (it was still connecting). Nothing was sent.", offline::NOT_CONNECTED, CONNECT_TIMEOUT.as_secs()),
                _ => format!("{}: couldn’t connect to {name} within {} s (no answer from the server). Nothing was sent.", offline::NOT_CONNECTED, CONNECT_TIMEOUT.as_secs()),
            };
            return Attach::Failed(text);
        }
        if let Some(s) = self.session().cloned() {
            // 14j: an agent's access reaches the database only through the
            // session it was opened for. An agent that took back a terminal
            // whose session the user opened never runs in that session.
            let agent_runs = self.running.as_ref().and_then(|r| self.blocks.iter().find(|b| b.id == r.block)).is_some_and(|b| b.by() == block::RunBy::Agent);
            match last_agent::agent_attach(s.agent(), self.agent.as_ref(), agent_runs, s.snapshot().txn.is_some()) {
                last_agent::AgentAttach::Use => {
                    // Who runs, again: the session may have been reopened
                    // since the block was stamped (no-op on a user's session).
                    s.set_runner(if agent_runs { jnana_db::Runner::Agent } else { jnana_db::Runner::User });
                    return Attach::Ready(s);
                }
                last_agent::AgentAttach::Refuse => {
                    // Its registered name (Qa19Bot), not its client's
                    // (live QA 13 Dec).
                    let name = self.held_write_agent();
                    return Attach::Failed(last_agent::agent_refused_text(&name));
                }
                last_agent::AgentAttach::Reopen => {
                    // Closing drops the user's session (nothing is open on
                    // it); the next one opens for the agent, with its access.
                    self.link = Link::Closed;
                    self.console.txn_ended();
                    self.ensure_open(cx);
                    cx.emit(TerminalEvent::StateChanged);
                    return if self.is_opening() { Attach::Wait } else { Attach::Failed("Not connected. Reconnect, then run it again.".into()) };
                }
            }
        }
        if self.held {
            return Attach::Failed(format!("{} waits for Connect.", self.connection_name(cx)));
        }
        // Not connected (canvas "terminal not connected"): not run, and no
        // retry from a run; Try again (or an agent's reconnect) is the way.
        if let Some(m) = self.not_connected_attach(cx) {
            return Attach::Failed(m);
        }
        // Agent truth (18 Dec): only a failed link goes back to Closed. This
        // was `mem::replace(&mut self.link, Link::Closed)`, which also put a
        // Waiting link back to Closed on every poll of a waiting run, so
        // each poll started a fresh attempt and its clock: no deadline.
        if let Link::Failed(m) = &self.link {
            let m = m.clone();
            self.link = Link::Closed;
            return Attach::Failed(format!("Couldn’t open the terminal’s connection: {m}"));
        }
        self.ensure_open(cx);
        if self.is_opening() { Attach::Wait } else { Attach::Failed("Not connected. Reconnect, then run it again.".into()) }
    }
}
