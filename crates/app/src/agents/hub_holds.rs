//! The hub's holds: which session holds which connection (one agent per
//! connection, 14i), release, and the agents working on a connection
//! (`impl Hub`, UI thread).
//!
//! Not here: the tabs themselves (hub_tabs.rs), the free functions that
//! front these for the rest of the app (hold_api.rs).

use gpui_kit::{App, Context, Entity, WeakEntity};
use jnana_terminal::TerminalTab;

use super::errors::{self, AgentError};
use super::{ClientId, Hub, code, record, release, sessions};

impl Hub {
    /// Whether session `token` holds `connection` now (14i).
    pub(super) fn holds(&self, token: &str, connection: uuid::Uuid) -> bool {
        self.sessions.get(token).is_some_and(|s| !s.expired(chrono::Utc::now()) && s.holds.iter().any(|(c, _)| *c == connection))
    }

    // -----------------------------------------------------------------------
    // 14i: one agent per connection
    // -----------------------------------------------------------------------

    /// Whether `id`'s session may work on `connection` (`connection_busy`
    /// when another session holds it: always on, 17j).
    pub(crate) fn check_hold(&self, id: ClientId, connection: uuid::Uuid, cx: &App) -> Result<(), AgentError> {
        let Some(token) = self.session_token(id) else { return Err(errors::client_gone()) };
        let name = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        self.sessions.check_hold(&token, connection, &name, chrono::Utc::now())
    }

    /// `id`'s session holds `connection` from its first terminal or file
    /// there; its terminals there offer Release.
    pub(crate) fn hold(&mut self, id: ClientId, connection: uuid::Uuid, cx: &mut Context<Self>) {
        let Some(token) = self.session_token(id) else { return };
        if self.sessions.hold(&token, connection, chrono::Utc::now()) {
            self.set_holds(&token, connection, true, cx);
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// Who holds `connection`: the agent's name, since when, and whether
    /// it is `id`'s own session.
    pub(crate) fn holder(&self, id: Option<ClientId>, connection: uuid::Uuid) -> Option<(String, chrono::DateTime<chrono::Utc>, bool)> {
        let mine = id.and_then(|id| self.session_token(id));
        self.sessions.holder(connection, chrono::Utc::now()).map(|(s, since)| (s.label().to_string(), since, Some(&s.token) == mine.as_ref()))
    }

    /// When the holder of `connection` left and when its hold frees, if it
    /// is a session that left (in its grace).
    pub(crate) fn holder_left(&self, connection: uuid::Uuid) -> Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> {
        self.sessions.holder(connection, chrono::Utc::now()).and_then(|(s, _)| s.left())
    }

    /// Canvas agent-status: who holds `connection` and what — its session,
    /// since when, whether its client left, and its terminals and files
    /// open there (what becomes the user's on Release).
    pub(crate) fn hold_of(&self, connection: uuid::Uuid, cx: &App) -> Option<release::Hold> {
        let (s, since) = self.sessions.holder(connection, chrono::Utc::now())?;
        let live = self.live.get(&s.token);
        let terminals: Vec<Entity<TerminalTab>> =
            live.map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).filter(|t| t.read(cx).connection() == connection).collect()).unwrap_or_default();
        let files: Vec<Entity<jnana_query::QueryTab>> =
            live.map(|l| l.files.iter().filter_map(WeakEntity::upgrade).filter(|f| f.read(cx).connection(cx) == Some(connection)).collect()).unwrap_or_default();
        // B2 (Run 7): the session's registered name, as the user knows it.
        // QA Run 12 (defect 8): "left a transaction open" only while it is
        // away and that transaction is still open.
        let txn_open = terminals.iter().any(|t| t.read(cx).agent_own_txn().is_some() && t.read(cx).txn(cx).is_some());
        let left_txn = s.left().is_some() && s.left_txn.contains(&connection) && txn_open;
        Some(release::Hold { token: s.token.clone(), agent: s.label().to_string(), since, left: s.left(), left_txn, dropped: s.dropped(), terminals, files })
    }

    /// Release: session `token`'s files on `connection` leave it, as they
    /// are (their strips say it released them).
    pub(crate) fn release_files_of(&mut self, token: &str, connection: uuid::Uuid, cx: &mut Context<Self>) -> Vec<Entity<jnana_query::QueryTab>> {
        let Some(live) = self.live.get_mut(token) else { return Vec::new() };
        let files: Vec<Entity<jnana_query::QueryTab>> = live.files.iter().filter_map(WeakEntity::upgrade).filter(|f| f.read(cx).connection(cx) == Some(connection)).collect();
        live.files.retain(|w| !files.iter().any(|f| f.entity_id() == w.entity_id()));
        if let Some(rec) = self.sessions.get_mut(token) {
            let paths: Vec<std::path::PathBuf> = files.iter().filter_map(|f| f.read(cx).file_path().map(std::path::Path::to_path_buf)).collect();
            rec.files.retain(|p| !paths.contains(p));
        }
        sessions::save(&self.sessions);
        cx.notify();
        files
    }

    /// The strip's Release on session `token`'s terminals on `connection`.
    fn set_holds(&self, token: &str, connection: uuid::Uuid, holds: bool, cx: &mut Context<Self>) {
        let tabs: Vec<Entity<TerminalTab>> = self.live.get(token).map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default();
        for tab in tabs {
            if tab.read(cx).connection() == connection {
                tab.update(cx, |t, cx| t.set_agent_holds(holds, cx));
            }
        }
    }

    /// Release (the strip or the Agent page): no session holds
    /// `connection` any more.
    pub(crate) fn release_connection(&mut self, connection: uuid::Uuid, cx: &mut Context<Self>) {
        let tokens = self.sessions.release(connection, chrono::Utc::now());
        // 17b: a code run working there ends ("Ended: you released the connection").
        cx.defer(move |cx| code::connection_released(connection, cx));
        for token in &tokens {
            self.set_holds(token, connection, false, cx);
            record::forget_session(token, cx);
            super::session_state::news::released(token, connection, cx);
        }
        if !tokens.is_empty() {
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// Every hold ends (agents off).
    pub(super) fn release_all(&mut self, cx: &mut Context<Self>) {
        let held = self.sessions.release_all();
        if held.is_empty() {
            return;
        }
        let tabs: Vec<Entity<TerminalTab>> = self.live.values().flat_map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade)).collect();
        for tab in tabs {
            tab.update(cx, |t, cx| t.set_agent_holds(false, cx));
        }
        sessions::save(&self.sessions);
        cx.notify();
    }

    /// A terminal or file on `connection` closed: a session with none of
    /// its tabs left there lets the connection go. `terminals` and `files`
    /// are the connection's tabs still open.
    pub(crate) fn recheck(
        &mut self,
        connection: uuid::Uuid,
        terminals: &[Entity<TerminalTab>],
        files: &[Entity<jnana_query::QueryTab>],
        cx: &mut Context<Self>,
    ) {
        // Each tab still open there, by the session it is (or was last) in.
        let mut left: Vec<String> = terminals.iter().filter_map(|t| self.session_of_terminal(t, cx)).collect();
        left.extend(files.iter().filter_map(|f| self.live.iter().find(|(_, l)| l.files.iter().any(|w| w.entity_id() == f.entity_id())).map(|(t, _)| t.clone())));
        let changed = self.sessions.release_unused(connection, chrono::Utc::now(), |token| left.iter().any(|t| t == token));
        if changed {
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// The connected agents working on `connection` now: the one holding
    /// it, and any with a terminal or file there (by client name, once).
    pub(crate) fn agents_on(&self, connection: uuid::Uuid, cx: &App) -> Vec<String> {
        let mut names = Vec::new();
        for c in &self.clients {
            let holds = self.holder(Some(c.id), connection).is_some_and(|(_, _, mine)| mine);
            let works = !self.session_terminals_on(c.id, connection, cx).is_empty()
                || self.files(c.id).iter().any(|f| f.read(cx).connection(cx) == Some(connection));
            if (holds || works) && !names.contains(&c.name) {
                names.push(c.name.clone());
            }
        }
        names
    }
}
