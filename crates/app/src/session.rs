//! Each connection's state as the window shows it ([`ConnState`]), and how
//! long it has lasted: the connection tab, the sidebar header and the status
//! bar all read it from here, so they always say the same thing.
//!
//! The state comes from [`Connections`] (session, status, liveness). The
//! shell adds what it alone sees: when each state began ("Connection lost
//! 2 min ago", "idle for 30 min") and the round trip of a ping after each
//! connect ("Connected · 12 ms").

use std::collections::HashMap;
use std::time::{Duration, Instant};

use jnana_connections::{ConnStatus, Connections};
use jnana_ui::status::ConnState;
use uuid::Uuid;

/// The window's view of a connection's session from the raw parts
/// [`Connections`] keeps: its status, whether a session object exists (a
/// "connecting" status over an existing session is a reconnect), and
/// whether the server dropped it.
pub fn derive(status: &ConnStatus, has_session: bool, lost: bool) -> ConnState {
    match status {
        ConnStatus::Connecting if has_session => ConnState::Reconnecting,
        ConnStatus::Connecting => ConnState::Connecting,
        ConnStatus::Connected if lost => ConnState::Lost,
        ConnStatus::Connected => ConnState::Connected,
        ConnStatus::Idle => ConnState::Idle,
        ConnStatus::Failed(e) => ConnState::Failed(e.clone()),
    }
}

/// The state of `id` now. The session's own status wins where it knows
/// more: reconnecting after a loss, or found lost by its keep-alive ping.
pub fn state_of(connections: &Connections, id: Uuid) -> ConnState {
    let status = connections.status(id);
    if let Some(conn) = connections.connection(id)
        && status == ConnStatus::Connected
    {
        match conn.status() {
            jnana_db::SessionStatus::Reconnecting => return ConnState::Reconnecting,
            jnana_db::SessionStatus::Lost => return ConnState::Lost,
            _ => {}
        }
    }
    // While reconnecting, `connection` still returns the session being replaced.
    let has_session = connections.connection(id).is_some();
    derive(&status, has_session, connections.is_lost(id))
}

#[derive(Clone, Debug)]
struct Track {
    state: ConnState,
    since: Instant,
}

/// When each connection's state began.
#[derive(Default)]
pub struct SessionWatch {
    tracks: HashMap<Uuid, Track>,
}

impl SessionWatch {
    /// Notes `id`'s state now; a change restarts its clock. Returns whether
    /// it changed.
    pub fn note(&mut self, id: Uuid, state: ConnState, now: Instant) -> bool {
        match self.tracks.get(&id) {
            Some(t) if t.state == state => false,
            _ => {
                self.tracks.insert(id, Track { state, since: now });
                true
            }
        }
    }

    /// How long `id` has been in its current state.
    pub fn since(&self, id: Uuid, now: Instant) -> Option<Duration> {
        self.tracks.get(&id).map(|t| now.saturating_duration_since(t.since))
    }

    pub fn forget(&mut self, id: Uuid) {
        self.tracks.remove(&id);
    }

    /// Re-reads `id`'s state and notes when it began; returns whether it
    /// changed. The round trip comes from the session's own keep-alive
    /// ping (see [`latency_of`]).
    pub fn refresh(&mut self, id: Uuid, connections: &Connections) -> bool {
        self.note(id, state_of(connections, id), Instant::now())
    }
}

/// The round trip of `id`'s last keep-alive ping (or of reaching the host
/// when it connected): "Connected · 12 ms".
pub fn latency_of(connections: &Connections, id: Uuid) -> Option<Duration> {
    connections.connection(id).and_then(|c| c.latency())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_raw_status_maps_to_one_state() {
        assert_eq!(derive(&ConnStatus::Connecting, false, false), ConnState::Connecting);
        assert_eq!(derive(&ConnStatus::Connecting, true, true), ConnState::Reconnecting);
        assert_eq!(derive(&ConnStatus::Connected, true, false), ConnState::Connected);
        assert_eq!(derive(&ConnStatus::Connected, true, true), ConnState::Lost);
        assert_eq!(derive(&ConnStatus::Idle, false, false), ConnState::Idle);
        assert_eq!(derive(&ConnStatus::Failed("no".into()), false, false), ConnState::Failed("no".into()));
    }

    #[test]
    fn a_state_keeps_its_clock_until_it_changes() {
        let id = Uuid::new_v4();
        let mut watch = SessionWatch::default();
        let t0 = Instant::now();
        assert!(watch.note(id, ConnState::Connected, t0));
        assert!(!watch.note(id, ConnState::Connected, t0 + Duration::from_secs(60)));
        assert_eq!(watch.since(id, t0 + Duration::from_secs(90)), Some(Duration::from_secs(90)));
        // Lost: a new clock.
        assert!(watch.note(id, ConnState::Lost, t0 + Duration::from_secs(100)));
        assert_eq!(watch.since(id, t0 + Duration::from_secs(220)), Some(Duration::from_secs(120)));
        watch.forget(id);
        assert_eq!(watch.since(id, t0), None);
    }
}
