//! The window's copy of each session's state, built only from the events
//! its [`jnana_db::Connection`] publishes (see [`crate::Connections`]'s
//! event bridge). Pure: it takes a batch of [`SessionEvent`]s and says what
//! to announce, so it is tested without a server or GPUI.

use std::collections::HashMap;

use jnana_db::{Epoch, InFlight, LostTxn, RollbackCause, SessionEvent, SessionSnapshot, TxnId};
use uuid::Uuid;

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
    ReconnectFailed { message: String },
}

/// How a transaction ended, as the session published it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnEnding {
    Committed(TxnId),
    RolledBack { txn: TxnId, cause: RollbackCause, statements: usize, rows_changed: u64 },
}

impl TxnEnding {
    pub fn txn(&self) -> TxnId {
        match self {
            TxnEnding::Committed(txn) | TxnEnding::RolledBack { txn, .. } => *txn,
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
    /// `link`, `running`, `latency`, `epoch` or `not_restored` changed (or
    /// the first state arrived).
    pub status: bool,
    /// The transaction opened, changed or ended.
    pub txn: bool,
    /// A statement entered the activity log.
    pub activity: bool,
    /// In the order published.
    pub typed: Vec<Typed>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Changes::default()
    }
}

/// Each connected session's last published [`SessionSnapshot`].
#[derive(Default)]
pub(crate) struct Projection {
    snapshots: HashMap<Uuid, SessionSnapshot>,
}

impl Projection {
    pub fn get(&self, id: Uuid) -> Option<&SessionSnapshot> {
        self.snapshots.get(&id)
    }

    /// Forgets `id` (disconnected, failed); returns its last snapshot.
    pub fn remove(&mut self, id: Uuid) -> Option<SessionSnapshot> {
        self.snapshots.remove(&id)
    }

    /// Applies a batch of `id`'s events, in order. With `keep` false (the
    /// session is no longer the connection's) nothing is stored and only
    /// the typed events are reported, so the last word of a closing session
    /// (its `TxnRolledBack { SessionLost }`) still reaches the window.
    pub fn apply(&mut self, id: Uuid, events: Vec<SessionEvent>, keep: bool) -> Changes {
        let mut changes = Changes::default();
        for event in events {
            match event {
                SessionEvent::State(next) => {
                    if !keep {
                        continue;
                    }
                    match self.snapshots.get(&id) {
                        // A state older than the one held (never expected:
                        // one stream per session, in order).
                        Some(old) if next.rev < old.rev => continue,
                        Some(old) => {
                            changes.status |=
                                old.link != next.link || old.running != next.running || old.latency != next.latency;
                            changes.txn |= old.txn != next.txn;
                            // A new session, or its settings replayed or dismissed.
                            changes.status |= old.epoch != next.epoch || old.not_restored != next.not_restored;
                        }
                        None => {
                            changes.status = true;
                            changes.txn |= next.txn.is_some();
                        }
                    }
                    self.snapshots.insert(id, next);
                }
                SessionEvent::TxnOpened(_) => changes.txn = true,
                SessionEvent::TxnCommitted(txn) => {
                    changes.txn = true;
                    changes.typed.push(Typed::TxnEnded(TxnEnding::Committed(txn)));
                }
                SessionEvent::TxnRolledBack { txn, cause, statements, rows_changed } => {
                    changes.txn = true;
                    changes.typed.push(Typed::TxnEnded(TxnEnding::RolledBack { txn, cause, statements, rows_changed }));
                }
                SessionEvent::DdlExecuted { .. } => changes.typed.push(Typed::Ddl),
                SessionEvent::LogAppended { .. } => changes.activity = true,
                SessionEvent::SessionLost { epoch, txn, in_flight, settings, temp_objects } => {
                    changes.typed.push(Typed::Notice(SessionNotice::Lost { epoch, txn, in_flight, settings, temp_objects }));
                }
                SessionEvent::Reconnected { epoch, not_restored } => {
                    changes.typed.push(Typed::Notice(SessionNotice::Reconnected { epoch, not_restored }));
                }
                SessionEvent::ReconnectFailed { message } => {
                    changes.typed.push(Typed::Notice(SessionNotice::ReconnectFailed { message }));
                }
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jnana_db::Link;

    use super::*;

    fn snap(rev: u64, link: Link) -> SessionSnapshot {
        SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: Epoch::FIRST, not_restored: vec![] }
    }

    #[test]
    fn the_first_state_is_a_status_change() {
        let mut p = Projection::default();
        let id = Uuid::new_v4();
        let c = p.apply(id, vec![SessionEvent::State(snap(0, Link::Connected))], true);
        assert!(c.status && !c.txn && !c.activity && c.typed.is_empty());
        assert_eq!(p.get(id).map(|s| s.link), Some(Link::Connected));
    }

    #[test]
    fn only_link_running_and_latency_are_status() {
        let mut p = Projection::default();
        let id = Uuid::new_v4();
        p.apply(id, vec![SessionEvent::State(snap(0, Link::Connected))], true);
        let mut s = snap(1, Link::Connected);
        s.latency = Some(Duration::from_millis(12));
        assert!(p.apply(id, vec![SessionEvent::State(s.clone())], true).status);
        // The same state again (a new rev, nothing the bar shows): quiet.
        s.rev = 2;
        assert!(p.apply(id, vec![SessionEvent::State(s.clone())], true).is_empty());
        s.rev = 3;
        s.link = Link::Lost;
        assert!(p.apply(id, vec![SessionEvent::State(s)], true).status);
        assert!(p.get(id).is_some_and(|s| s.link == Link::Lost));
        // An older state is ignored.
        assert!(p.apply(id, vec![SessionEvent::State(snap(1, Link::Connected))], true).is_empty());
        assert!(p.get(id).is_some_and(|s| s.link == Link::Lost));
    }

    #[test]
    fn typed_events_follow_the_batch_in_order() {
        let mut p = Projection::default();
        let id = Uuid::new_v4();
        p.apply(id, vec![SessionEvent::State(snap(0, Link::Connected))], true);
        let c = p.apply(
            id,
            vec![
                SessionEvent::DdlExecuted { statement: "CREATE TABLE x (a int)".into() },
                SessionEvent::LogAppended { seq: 7 },
                SessionEvent::LogAppended { seq: 8 },
            ],
            true,
        );
        assert!(c.activity && !c.status && !c.txn);
        assert_eq!(c.typed, vec![Typed::Ddl]);
    }

    #[test]
    fn notices_and_a_closed_session_s_last_word() {
        let mut p = Projection::default();
        let id = Uuid::new_v4();
        let c = p.apply(
            id,
            vec![
                SessionEvent::SessionLost {
                    epoch: Epoch::FIRST,
                    txn: None,
                    in_flight: Some(InFlight::Unknown { statement: "SELECT 1".into() }),
                    settings: vec!["SET ROLE r".into()],
                    temp_objects: vec![],
                },
                SessionEvent::Reconnected { epoch: Epoch::for_test(2), not_restored: vec!["SET ROLE r".into()] },
                SessionEvent::ReconnectFailed { message: "refused".into() },
            ],
            true,
        );
        assert_eq!(
            c.typed,
            vec![
                Typed::Notice(SessionNotice::Lost {
                    epoch: Epoch::FIRST,
                    txn: None,
                    in_flight: Some(InFlight::Unknown { statement: "SELECT 1".into() }),
                    settings: vec!["SET ROLE r".into()],
                    temp_objects: vec![],
                }),
                Typed::Notice(SessionNotice::Reconnected { epoch: Epoch::for_test(2), not_restored: vec!["SET ROLE r".into()] }),
                Typed::Notice(SessionNotice::ReconnectFailed { message: "refused".into() }),
            ]
        );
        // Not kept: no state is stored, typed events still go out.
        let c = p.apply(
            id,
            vec![
                SessionEvent::DdlExecuted { statement: "DROP TABLE x".into() },
                SessionEvent::State(snap(9, Link::Closed)),
            ],
            false,
        );
        assert!(p.get(id).is_none());
        assert!(!c.status);
        assert_eq!(c.typed.len(), 1);
    }
}
