//! The window's copy of each session's state, built only from the events
//! its [`jnana_db::Connection`] publishes (see [`crate::Connections`]'s
//! event bridge). Pure: it takes a batch of [`ConnectionEvent`]s and says
//! what to announce, so it is tested without a server or GPUI.

use std::collections::{BTreeMap, HashMap};

use jnana_db::{
    Capabilities, ConnectionEvent, Epoch, InFlight, Link, LostTxn, PoolSnapshot, RollbackCause, ServerInfo, SessionEvent,
    SessionId, SessionSnapshot, TxnId, UiConnection,
};
use uuid::Uuid;

/// One query connection (a pooled server session) of one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionKey {
    pub connection: Uuid,
    pub session: SessionId,
}

impl SessionKey {
    pub fn new(connection: Uuid, session: SessionId) -> Self {
        Self { connection, session }
    }

    /// The connection's first query connection (S1, opened at connect; the
    /// pool may close it later). For tests and stand-ins.
    pub fn first(connection: Uuid) -> Self {
        Self { connection, session: SessionId::FIRST }
    }
}

/// Something the session said happened to it, for the tab that last ran on
/// the connection (or its front tab).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionNotice {
    /// Session `epoch` was found lost, with what went with it: its
    /// transaction (rolled back by the server), the statement in flight,
    /// the user's settings and temporary tables.
    Lost {
        epoch: Epoch,
        txn: Option<LostTxn>,
        in_flight: Option<InFlight>,
        settings: Vec<String>,
        temp_objects: Vec<String>,
    },
    /// A fresh session `epoch` replaced the old one (Jnana's recovery or
    /// the user's Reconnect). `not_restored`: the user's settings it did
    /// not run again.
    Reconnected { epoch: Epoch, not_restored: Vec<String> },
    /// Reconnecting after a loss failed; the session stays lost.
    ReconnectFailed { message: String, by: jnana_db::Speaker },
}

/// How a transaction ended, as the session published it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnEnding {
    Committed(TxnId),
    RolledBack { txn: TxnId, cause: RollbackCause, statements: usize, rows_changed: u64 },
    /// The session ended with a statement committing `txn` in flight
    /// (db's `TxnOutcomeUnknown`): it may or may not have committed. Never
    /// shown or told as committed or as rolled back; `statements` and
    /// `rows_changed` are what it held, of unknown fate, never "lost".
    /// `inside`: a statement ended it itself (a procedure or block), and the
    /// server doesn't say how (db's `TxnEndedUnseen`).
    /// `prepared`: PostgreSQL's `PREPARE TRANSACTION` took it (db's
    /// `TxnPrepared`): it waits to be finished.
    Unknown { txn: TxnId, statements: usize, rows_changed: u64, inside: bool, prepared: bool },
}

impl TxnEnding {
    pub fn txn(&self) -> TxnId {
        match self {
            TxnEnding::Committed(txn) | TxnEnding::RolledBack { txn, .. } | TxnEnding::Unknown { txn, .. } => *txn,
        }
    }
}

/// A typed event of a batch, announced after the batch's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Typed {
    TxnEnded(TxnEnding),
    Ddl,
    Notice(SessionNotice),
}

/// What one batch of events changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    /// A session's `link`, `running`, `latency`, `epoch` or `not_restored`
    /// changed (or its first state arrived), or the capabilities changed.
    pub status: bool,
    /// A session opened or closed, or the pool or the UI connection changed.
    pub sessions: bool,
    /// Sessions whose transaction opened, changed or ended.
    pub txn: Vec<SessionId>,
    /// A statement entered the activity log.
    pub activity: bool,
    /// In the order published.
    pub typed: Vec<(SessionId, Typed)>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Changes::default()
    }

    fn txn(&mut self, s: SessionId) {
        if !self.txn.contains(&s) {
            self.txn.push(s);
        }
    }
}

/// One connection as last published: its capabilities, open query
/// connections, pool and UI connection.
#[derive(Debug, Default, Clone)]
pub(crate) struct ConnView {
    pub capabilities: Option<Capabilities>,
    /// Open sessions by id: their state (once published) and server details.
    pub sessions: BTreeMap<SessionId, (Option<SessionSnapshot>, ServerInfo)>,
    pub pool: Option<PoolSnapshot>,
    pub ui: Option<UiConnection>,
    /// Sessions whose loss was told and that have not reconnected yet.
    pub told_lost: Vec<SessionId>,
}

impl ConnView {
    /// Whether a tab holds query connection `session` (unknown before the
    /// first pool snapshot: taken as held).
    pub fn held(&self, session: SessionId) -> bool {
        self.pool.as_ref().is_none_or(|p| p.conn(session).is_none_or(|c| c.holder.is_some()))
    }
}

/// The worst link over the open sessions: `Lost` > `Reconnecting` >
/// `Connected`; `Closed` only when none is open.
pub(crate) fn aggregate_link(links: impl IntoIterator<Item = Link>) -> Option<Link> {
    let rank = |l: Link| match l {
        Link::Lost => 3,
        Link::Reconnecting => 2,
        Link::Connected => 1,
        Link::Closed => 0,
    };
    links.into_iter().max_by_key(|l| rank(*l))
}

/// Each connection's last published sessions and capabilities.
#[derive(Default)]
pub(crate) struct Projection {
    conns: HashMap<Uuid, ConnView>,
}

impl Projection {
    pub fn connection(&self, id: Uuid) -> Option<&ConnView> {
        self.conns.get(&id)
    }

    pub fn get(&self, key: SessionKey) -> Option<&SessionSnapshot> {
        self.conns.get(&key.connection)?.sessions.get(&key.session)?.0.as_ref()
    }

    pub fn info(&self, key: SessionKey) -> Option<&ServerInfo> {
        self.conns.get(&key.connection)?.sessions.get(&key.session).map(|(_, i)| i)
    }

    /// The connection's aggregate link (see [`aggregate_link`]). A free
    /// query connection found lost doesn't count (the pool closes it
    /// quietly), unless every one is lost.
    pub fn link(&self, id: Uuid) -> Option<Link> {
        let c = self.conns.get(&id)?;
        let links = || c.sessions.iter().filter_map(|(sid, (s, _))| s.as_ref().map(|s| (*sid, s.link)));
        aggregate_link(links().filter(|(sid, l)| *l == Link::Connected || c.held(*sid)).map(|(_, l)| l))
            .or_else(|| aggregate_link(links().map(|(_, l)| l)))
    }

    /// Why the connection's lost session ended, the one the window holds
    /// first.
    pub fn lost_end(&self, id: Uuid) -> Option<jnana_db::SessionEnd> {
        let c = self.conns.get(&id)?;
        let mut lost: Vec<_> = c.sessions.iter().filter_map(|(sid, (s, _))| s.as_ref().filter(|s| s.link == Link::Lost).map(|s| (!c.held(*sid), *sid, s))).collect();
        lost.sort_by_key(|(unheld, sid, _)| (*unheld, *sid));
        lost.first().and_then(|(_, _, s)| s.ended.clone())
    }

    /// Board CS: the connection's own link, not the worst of its sessions:
    /// Connected while any session is; else Reconnecting while one is; else
    /// Lost when every held one is. A lost session among live ones is
    /// counted ([`Self::lost_sessions`]), never the connection's state.
    pub fn own_link(&self, id: Uuid) -> Option<Link> {
        let c = self.conns.get(&id)?;
        let links: Vec<Link> = c.sessions.iter().filter_map(|(sid, (s, _))| s.as_ref().filter(|s| s.link == Link::Connected || c.held(*sid)).map(|s| s.link)).collect();
        [Link::Connected, Link::Reconnecting, Link::Lost].into_iter().find(|l| links.contains(l)).or_else(|| self.link(id))
    }

    /// Board CS: the held sessions of `id` whose link is lost.
    pub fn lost_sessions(&self, id: Uuid) -> Vec<SessionId> {
        let Some(c) = self.conns.get(&id) else { return Vec::new() };
        c.sessions.iter().filter(|(sid, (s, _))| c.held(**sid) && s.as_ref().is_some_and(|s| s.link == Link::Lost)).map(|(sid, _)| *sid).collect()
    }

    /// Forgets `id` (disconnected, failed); returns whether any of its
    /// sessions held a transaction, and which.
    pub fn remove(&mut self, id: Uuid) -> Vec<SessionId> {
        self.conns
            .remove(&id)
            .map(|c| c.sessions.into_iter().filter(|(_, (s, _))| s.as_ref().is_some_and(|s| s.txn.is_some())).map(|(k, _)| k).collect())
            .unwrap_or_default()
    }

    /// Applies a batch of `id`'s events, in order. With `keep` false (the
    /// connection is no longer `id`'s) nothing is stored and only the typed
    /// events are reported, so the last word of a closing session (its
    /// `TxnRolledBack { SessionLost }`) still reaches the window. A
    /// session's `keep: false` rule applies per session too: events of a
    /// session not open (closed) only report their typed part.
    pub fn apply(&mut self, id: Uuid, events: Vec<ConnectionEvent>, keep: bool) -> Changes {
        let mut changes = Changes::default();
        for event in events {
            match event {
                ConnectionEvent::Capabilities(caps) => {
                    if !keep {
                        continue;
                    }
                    let c = self.conns.entry(id).or_default();
                    if c.capabilities.as_ref() != Some(&caps) {
                        c.capabilities = Some(caps);
                        changes.status = true;
                    }
                }
                ConnectionEvent::SessionOpened { session, info } => {
                    if !keep {
                        continue;
                    }
                    let c = self.conns.entry(id).or_default();
                    match c.sessions.get_mut(&session) {
                        // Reconnected (or known already): new server details.
                        Some(slot) => slot.1 = info,
                        None => {
                            c.sessions.insert(session, (None, info));
                            changes.sessions = true;
                        }
                    }
                    changes.status = true;
                }
                ConnectionEvent::SessionClosed { session } => {
                    if let Some(c) = self.conns.get_mut(&id)
                        && let Some((snap, _)) = c.sessions.remove(&session)
                    {
                        changes.sessions = true;
                        changes.status = true;
                        if snap.is_some_and(|s| s.txn.is_some()) {
                            changes.txn(session);
                        }
                    }
                }
                ConnectionEvent::Session { session, event } => self.apply_session(id, session, event, keep, &mut changes),
                ConnectionEvent::Pool(pool) => {
                    if !keep {
                        continue;
                    }
                    let c = self.conns.entry(id).or_default();
                    if c.pool.as_ref() != Some(&pool) {
                        c.pool = Some(pool);
                        changes.sessions = true;
                        changes.status = true;
                    }
                }
                ConnectionEvent::UiConnection(ui) => {
                    if !keep {
                        continue;
                    }
                    let c = self.conns.entry(id).or_default();
                    if c.ui.as_ref() != Some(&ui) {
                        c.ui = Some(ui);
                        changes.sessions = true;
                    }
                }
            }
        }
        changes
    }

    fn apply_session(&mut self, id: Uuid, session: SessionId, event: SessionEvent, keep: bool, changes: &mut Changes) {
        let open = keep && self.conns.get(&id).is_some_and(|c| c.sessions.contains_key(&session));
        match event {
            SessionEvent::State(next) => {
                if !open {
                    return;
                }
                let slot = &mut self.conns.get_mut(&id).expect("open").sessions.get_mut(&session).expect("open").0;
                match slot {
                    // A state older than the one held (never expected: one
                    // stream per session, in order).
                    Some(old) if next.rev < old.rev => return,
                    Some(old) => {
                        changes.status |= old.link != next.link || old.running != next.running || old.latency != next.latency;
                        if old.txn != next.txn {
                            changes.txn(session);
                        }
                        // A new session, or its settings replayed or dismissed.
                        changes.status |= old.epoch != next.epoch || old.not_restored != next.not_restored;
                    }
                    None => {
                        changes.status = true;
                        if next.txn.is_some() {
                            changes.txn(session);
                        }
                    }
                }
                *slot = Some(next);
            }
            SessionEvent::TxnOpened(_) => changes.txn(session),
            SessionEvent::TxnCommitted(txn) => {
                changes.txn(session);
                changes.typed.push((session, Typed::TxnEnded(TxnEnding::Committed(txn))));
            }
            SessionEvent::TxnRolledBack { txn, cause, statements, rows_changed } => {
                changes.txn(session);
                changes.typed.push((session, Typed::TxnEnded(TxnEnding::RolledBack { txn, cause, statements, rows_changed })));
            }
            // Comes instead of either ending, never with one: announced on
            // the same path so every tab and terminal hears it where it
            // hears the others, as neither.
            SessionEvent::TxnOutcomeUnknown { txn, .. } => {
                changes.txn(session);
                changes.typed.push((
                    session,
                    Typed::TxnEnded(TxnEnding::Unknown { txn: txn.id, statements: txn.statements, rows_changed: txn.rows_changed, inside: false, prepared: false }),
                ));
            }
            SessionEvent::TxnEndedUnseen(txn) => {
                changes.txn(session);
                changes.typed.push((
                    session,
                    Typed::TxnEnded(TxnEnding::Unknown { txn: txn.id, statements: txn.statements, rows_changed: txn.rows_changed, inside: true, prepared: false }),
                ));
            }
            SessionEvent::TxnPrepared(txn) => {
                changes.txn(session);
                changes.typed.push((
                    session,
                    Typed::TxnEnded(TxnEnding::Unknown { txn: txn.id, statements: txn.statements, rows_changed: txn.rows_changed, inside: true, prepared: true }),
                ));
            }
            SessionEvent::DdlExecuted { .. } => changes.typed.push((session, Typed::Ddl)),
            SessionEvent::LogAppended { .. } => changes.activity = true,
            // A free query connection's loss and recovery concern no tab:
            // the pool closes or replaces it quietly. One whose loss a tab
            // was told of is told how it went, held or not by then (the
            // loss itself ends what held it), or "reconnecting" stays.
            SessionEvent::SessionLost { .. } | SessionEvent::Reconnected { .. } | SessionEvent::ReconnectFailed { .. }
                if !self.conns.get(&id).is_none_or(|c| c.held(session) || c.told_lost.contains(&session)) => {}
            SessionEvent::SessionLost { epoch, txn, in_flight, settings, temp_objects, end: _ } => {
                if let Some(c) = self.conns.get_mut(&id)
                    && !c.told_lost.contains(&session)
                {
                    c.told_lost.push(session);
                }
                changes.typed.push((session, Typed::Notice(SessionNotice::Lost { epoch, txn, in_flight, settings, temp_objects })));
            }
            SessionEvent::Reconnected { epoch, not_restored } => {
                if let Some(c) = self.conns.get_mut(&id) {
                    c.told_lost.retain(|s| *s != session);
                }
                changes.typed.push((session, Typed::Notice(SessionNotice::Reconnected { epoch, not_restored })));
            }
            SessionEvent::ReconnectFailed { message, by } => {
                changes.typed.push((session, Typed::Notice(SessionNotice::ReconnectFailed { message, by })));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jnana_db::{CancelPath, Link};

    use super::*;

    const S1: SessionId = SessionId::FIRST;

    fn snap(rev: u64, link: Link) -> SessionSnapshot {
        SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: Epoch::FIRST, not_restored: vec![], ended: None }
    }

    fn st(session: SessionId, s: SessionSnapshot) -> ConnectionEvent {
        ConnectionEvent::Session { session, event: SessionEvent::State(s) }
    }

    fn ev(session: SessionId, event: SessionEvent) -> ConnectionEvent {
        ConnectionEvent::Session { session, event }
    }

    fn opened(session: SessionId) -> ConnectionEvent {
        ConnectionEvent::SessionOpened { session, info: ServerInfo::default() }
    }

    /// A projection with `id`'s S1 open and connected.
    fn connected() -> (Projection, Uuid) {
        let mut p = Projection::default();
        let id = Uuid::new_v4();
        p.apply(id, vec![opened(S1), st(S1, snap(0, Link::Connected))], true);
        (p, id)
    }

    #[test]
    fn the_first_state_is_a_status_change() {
        let mut p = Projection::default();
        let id = Uuid::new_v4();
        let caps = Capabilities { engine: jnana_db::Engine::Postgres.capabilities(), cancel: CancelPath::ControlSession, session_limit: 4 };
        let setup = p.apply(id, vec![ConnectionEvent::Capabilities(caps.clone()), opened(S1)], true);
        assert!(setup.sessions);
        assert_eq!(p.connection(id).and_then(|c| c.capabilities.clone()), Some(caps));
        // The first state alone changes the status.
        let c = p.apply(id, vec![st(S1, snap(0, Link::Connected))], true);
        assert!(c.status && c.txn.is_empty() && !c.activity && c.typed.is_empty());
        assert_eq!(p.get(SessionKey::first(id)).map(|s| s.link), Some(Link::Connected));
    }

    #[test]
    fn only_link_running_and_latency_are_status() {
        let (mut p, id) = connected();
        let mut s = snap(1, Link::Connected);
        s.latency = Some(Duration::from_millis(12));
        assert!(p.apply(id, vec![st(S1, s.clone())], true).status);
        // The same state again (a new rev, nothing the bar shows): quiet.
        s.rev = 2;
        assert!(p.apply(id, vec![st(S1, s.clone())], true).is_empty());
        s.rev = 3;
        s.link = Link::Lost;
        assert!(p.apply(id, vec![st(S1, s)], true).status);
        assert_eq!(p.link(id), Some(Link::Lost));
        // An older state is ignored.
        assert!(p.apply(id, vec![st(S1, snap(1, Link::Connected))], true).is_empty());
        assert_eq!(p.link(id), Some(Link::Lost));
    }

    #[test]
    fn the_aggregate_link_is_the_worst_open_session() {
        assert_eq!(aggregate_link([Link::Connected, Link::Lost, Link::Reconnecting]), Some(Link::Lost));
        assert_eq!(aggregate_link([Link::Connected, Link::Reconnecting]), Some(Link::Reconnecting));
        assert_eq!(aggregate_link([Link::Connected, Link::Connected]), Some(Link::Connected));
        assert_eq!(aggregate_link([Link::Closed]), Some(Link::Closed));
        assert_eq!(aggregate_link([]), None);
        let (mut p, id) = connected();
        let s2 = SessionId::new(2);
        p.apply(id, vec![opened(s2), st(s2, snap(0, Link::Lost))], true);
        assert_eq!(p.link(id), Some(Link::Lost));
        let c = p.apply(id, vec![ConnectionEvent::SessionClosed { session: s2 }], true);
        assert!(c.sessions);
        assert_eq!(p.link(id), Some(Link::Connected));
    }

    /// Board CS rows 2 and 3: one lost session among live ones is counted;
    /// the connection stays Connected. Only when every held one is lost is
    /// the connection lost.
    #[test]
    fn a_lost_session_is_counted_not_the_connection_s_state() {
        let (mut p, id) = connected();
        let s2 = SessionId::new(2);
        p.apply(id, vec![opened(s2), st(s2, snap(0, Link::Lost))], true);
        assert_eq!(p.link(id), Some(Link::Lost), "the worst link, as before");
        assert_eq!(p.own_link(id), Some(Link::Connected), "the connection's own");
        assert_eq!(p.lost_sessions(id), vec![s2]);
        p.apply(id, vec![st(S1, snap(1, Link::Reconnecting))], true);
        assert_eq!(p.own_link(id), Some(Link::Reconnecting));
        p.apply(id, vec![st(S1, snap(2, Link::Lost))], true);
        assert_eq!(p.own_link(id), Some(Link::Lost), "every session lost");
        assert_eq!(p.lost_sessions(id).len(), 2);
    }

    #[test]
    fn typed_events_follow_the_batch_in_order_per_session() {
        let (mut p, id) = connected();
        let s2 = SessionId::new(2);
        p.apply(id, vec![opened(s2), st(s2, snap(0, Link::Connected))], true);
        let c = p.apply(
            id,
            vec![
                ev(s2, SessionEvent::DdlExecuted { statement: "CREATE TABLE x (a int)".into() }),
                ev(S1, SessionEvent::LogAppended { seq: 7 }),
                ev(s2, SessionEvent::TxnOpened(TxnId::for_test(3))),
            ],
            true,
        );
        assert!(c.activity && !c.status);
        assert_eq!(c.txn, vec![s2]);
        assert_eq!(c.typed, vec![(s2, Typed::Ddl)]);
    }

    #[test]
    fn notices_and_a_closed_session_s_last_word() {
        let (mut p, id) = connected();
        let c = p.apply(
            id,
            vec![
                ev(S1, SessionEvent::SessionLost {
                    end: jnana_db::SessionEnd::Unknown,
                    epoch: Epoch::FIRST,
                    txn: None,
                    in_flight: Some(InFlight::Unknown { statement: "SELECT 1".into() }),
                    settings: vec!["SET ROLE r".into()],
                    temp_objects: vec![],
                }),
                ev(S1, SessionEvent::Reconnected { epoch: Epoch::for_test(2), not_restored: vec!["SET ROLE r".into()] }),
                ev(S1, SessionEvent::ReconnectFailed { message: "refused".into(), by: Default::default() }),
            ],
            true,
        );
        assert_eq!(c.typed.len(), 3);
        assert!(matches!(c.typed[0], (S1, Typed::Notice(SessionNotice::Lost { .. }))));
        // Not kept: no state is stored, typed events still go out.
        let id2 = Uuid::new_v4();
        let c = p.apply(
            id2,
            vec![ev(S1, SessionEvent::DdlExecuted { statement: "DROP TABLE x".into() }), st(S1, snap(9, Link::Closed))],
            false,
        );
        assert!(p.get(SessionKey::first(id2)).is_none());
        assert!(!c.status);
        assert_eq!(c.typed.len(), 1);
    }

    fn pool_of(conns: &[(SessionId, Option<u64>)]) -> ConnectionEvent {
        ConnectionEvent::Pool(jnana_db::PoolSnapshot {
            limit: 4,
            conns: conns
                .iter()
                .map(|(session, holder)| jnana_db::PooledConn {
                    session: *session,
                    holder: holder.map(jnana_db::Borrower),
                    last_holder: holder.map(jnana_db::Borrower),
                    busy: false,
                    busy_since: None,
                    pin: None,
                    idle_since: None,
                })
                .collect(),
            waiting: vec![],
            opening: 0,
            terminals: vec![],
        })
    }

    fn lost(epoch: Epoch) -> SessionEvent {
        SessionEvent::SessionLost { epoch, txn: None, in_flight: None, settings: vec![], temp_objects: vec![], end: jnana_db::SessionEnd::Unknown }
    }

    #[test]
    fn a_free_connection_is_lost_quietly() {
        let (mut p, id) = connected();
        let s2 = SessionId::new(2);
        let c = p.apply(id, vec![opened(s2), st(s2, snap(0, Link::Connected)), pool_of(&[(S1, None), (s2, Some(7))])], true);
        assert!(c.sessions, "the pool is part of the sessions' view");
        // S1, free, is lost: no notice, and the connection still reads connected.
        let c = p.apply(id, vec![st(S1, snap(1, Link::Lost)), ev(S1, lost(Epoch::FIRST))], true);
        assert!(c.typed.is_empty());
        assert_eq!(p.link(id), Some(Link::Connected));
        // S2, held by a tab, is lost: its tab is told.
        let c = p.apply(id, vec![st(s2, snap(1, Link::Lost)), ev(s2, lost(Epoch::FIRST))], true);
        assert_eq!(c.typed.len(), 1);
        assert_eq!(p.link(id), Some(Link::Lost));
    }

    #[test]
    fn a_tab_told_of_a_loss_hears_of_the_reconnect_after_it_lets_go() {
        let (mut p, id) = connected();
        p.apply(id, vec![pool_of(&[(S1, Some(7))]), st(S1, snap(1, Link::Lost)), ev(S1, lost(Epoch::FIRST))], true);
        let back = ev(S1, SessionEvent::Reconnected { epoch: Epoch::for_test(2), not_restored: vec![] });
        let c = p.apply(id, vec![pool_of(&[(S1, None)]), back.clone()], true);
        assert!(matches!(c.typed.as_slice(), [(S1, Typed::Notice(SessionNotice::Reconnected { .. }))]));
        // Once told, a free session is quiet again.
        assert!(p.apply(id, vec![back], true).typed.is_empty());
    }

    #[test]
    fn every_connection_lost_reads_lost() {
        let (mut p, id) = connected();
        p.apply(id, vec![pool_of(&[(S1, None)]), st(S1, snap(1, Link::Lost))], true);
        assert_eq!(p.link(id), Some(Link::Lost));
    }

    #[test]
    fn the_ui_connection_is_projected() {
        let (mut p, id) = connected();
        let ui = jnana_db::UiConnection { open: true, session_id: Some("25366".into()), busy: false, since: None };
        let c = p.apply(id, vec![ConnectionEvent::UiConnection(ui.clone())], true);
        assert!(c.sessions);
        assert_eq!(p.connection(id).and_then(|c| c.ui.clone()), Some(ui));
    }
}
