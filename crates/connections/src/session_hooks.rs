//! For headless tests: several query sessions on a simulated connection, each
//! opened, held by a tab, lost, brought back or closed by the pool, with the
//! events a real connection publishes, in its order (`db` `session.rs`:
//! `SessionLost` then the state; `State(Reconnecting)`, then `Reconnected`
//! and the state; `connection.rs` / `pool.rs`: `SessionClosed`, then the pool).
//! No transaction is open on them: a loss with one also says its rollback.
//!
//! Not here: the connection itself (`model.rs`, `simulate_session`), or any
//! session's answers to what is run on it (each tab's `simulate`).

use gpui_kit::{Context, EntityId};
use jnana_db::{ConnectionEvent, Epoch, Link, PoolSnapshot, PooledConn, ServerInfo, SessionEnd, SessionEvent, SessionId, SessionSnapshot};
use uuid::Uuid;

use crate::model::{ConnectionRegistry, borrower};
use crate::projection::SessionKey;

impl ConnectionRegistry {
    /// Query session `n` of simulated `id` (1: the one it was simulated
    /// with), connected, and held by tab `holder` (`None`: free).
    pub fn open_session_for_test(&mut self, id: Uuid, n: u8, holder: Option<EntityId>, cx: &mut Context<Self>) -> SessionKey {
        let session = SessionId::new(n);
        let key = SessionKey::new(id, session);
        let mut events = Vec::new();
        if self.snapshot(key).is_none() {
            events.push(ConnectionEvent::SessionOpened { session, info: ServerInfo::default() });
            events.push(state(session, self.next_state(key, Link::Connected)));
        }
        events.push(ConnectionEvent::Pool(self.pool_with(id, session, Some(holder))));
        self.push_connection_events(id, events, cx);
        key
    }

    /// `key`'s tab gives it back to the pool.
    pub fn release_session_for_test(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        let pool = self.pool_with(key.connection, key.session, Some(None));
        self.push_connection_events(key.connection, vec![ConnectionEvent::Pool(pool)], cx);
    }

    /// `key` is found lost.
    pub fn lose_session_for_test(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        let mut next = self.next_state(key, Link::Lost);
        next.ended = Some(SessionEnd::Unknown);
        let lost = SessionEvent::SessionLost {
            end: SessionEnd::Unknown,
            epoch: next.epoch,
            txn: None,
            in_flight: None,
            settings: Vec::new(),
            temp_objects: Vec::new(),
        };
        let events = vec![ConnectionEvent::Session { session: key.session, event: lost }, state(key.session, next)];
        self.push_connection_events(key.connection, events, cx);
    }

    /// Lost `key` is reconnected in place.
    pub fn bring_back_session_for_test(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        let reconnecting = self.next_state(key, Link::Reconnecting);
        self.push_connection_events(key.connection, vec![state(key.session, reconnecting)], cx);
        let mut back = self.next_state(key, Link::Connected);
        back.epoch = Epoch::for_test(back.epoch.get() + 1);
        back.ended = None;
        let said = SessionEvent::Reconnected { epoch: back.epoch, not_restored: Vec::new() };
        let events = vec![ConnectionEvent::Session { session: key.session, event: said }, state(key.session, back)];
        self.push_connection_events(key.connection, events, cx);
    }

    /// The pool closes `key`, free (a held one stays with its tab).
    pub fn close_session_for_test(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        let pool = self.pool_with(key.connection, key.session, None);
        let events = vec![ConnectionEvent::SessionClosed { session: key.session }, ConnectionEvent::Pool(pool)];
        self.push_connection_events(key.connection, events, cx);
    }

    /// `key`'s next published state, on `link`.
    fn next_state(&self, key: SessionKey, link: Link) -> SessionSnapshot {
        let was = self.snapshot(key);
        SessionSnapshot {
            rev: was.map_or(0, |s| s.rev + 1),
            link,
            txn: None,
            running: None,
            latency: None,
            epoch: was.map_or(Epoch::FIRST, |s| s.epoch),
            not_restored: Vec::new(),
            ended: was.and_then(|s| s.ended.clone()),
        }
    }

    /// The pool as last published, with `session` set to `holder`; `None`:
    /// without it.
    fn pool_with(&self, id: Uuid, session: SessionId, holder: Option<Option<EntityId>>) -> PoolSnapshot {
        let was = self.pool(id);
        let mut conns: Vec<PooledConn> = was.map(|p| p.conns.clone()).unwrap_or_default();
        conns.retain(|c| c.session != session);
        if let Some(holder) = holder {
            let holder = holder.map(borrower);
            conns.push(PooledConn { session, holder, last_holder: holder, busy: false, busy_since: None, pin: None, idle_since: None });
        }
        conns.sort_by_key(|c| c.session.number());
        let limit = self.profile(id).map_or(4, |p| p.session_limit()).max(conns.len().min(u8::MAX as usize) as u8);
        PoolSnapshot { limit, conns, waiting: Vec::new(), opening: 0, terminals: Vec::new() }
    }
}

fn state(session: SessionId, snapshot: SessionSnapshot) -> ConnectionEvent {
    ConnectionEvent::Session { session, event: SessionEvent::State(snapshot) }
}
