//! Each connection's state as the window shows it ([`ConnState`]), and how
//! long it has lasted: the connection tab, the sidebar header and the status
//! bar all read it from here, so they always say the same thing.
//!
//! The state comes only from [`Connections`]: its status and the session's
//! projection (the `link` its events last published). The shell adds what it
//! alone sees: when each state began ("Session lost 2 min ago", "idle
//! for 30 min"), noted on every `StatusChanged`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use jnana_connections::{ConnStatus, ConnectionRegistry};
use jnana_db::Link;
use jnana_ui::status::ConnState;
use uuid::Uuid;

/// The window's view of a connection from what [`Connections`] keeps: its
/// status, and the link its session last published (none before it opens).
pub fn derive(status: &ConnStatus, link: Option<Link>) -> ConnState {
    match (status, link) {
        (ConnStatus::Connecting, Some(Link::Reconnecting)) => ConnState::Reconnecting,
        (ConnStatus::Connecting, _) => ConnState::Connecting,
        (ConnStatus::Connected, Some(Link::Lost)) => ConnState::Lost,
        (ConnStatus::Connected, _) => ConnState::Connected,
        (ConnStatus::Idle, _) => ConnState::Idle,
        (ConnStatus::Failed(e), _) => ConnState::Failed(e.clone()),
    }
}

/// The state of `id` now, from the projection: the connection's own
/// (board CS), never the worst of its sessions; lost ones are counted
/// apart ([`ConnectionRegistry::lost_sessions`]).
pub fn state_of(connections: &ConnectionRegistry, id: Uuid) -> ConnState {
    match derive(&connections.status(id), connections.own_link(id)) {
        // Open, and its tunnel says nothing: not green.
        ConnState::Connected if connections.tunnel_silent(id) => ConnState::NotAnswering,
        state => state,
    }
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
    /// changed. Called on `StatusChanged`.
    pub fn refresh(&mut self, id: Uuid, connections: &ConnectionRegistry) -> bool {
        self.note(id, state_of(connections, id), Instant::now())
    }
}

/// The round trip of `id`'s last keep-alive ping (or of reaching the host
/// when it connected): "Connected · 12 ms".
pub fn latency_of(connections: &ConnectionRegistry, id: Uuid) -> Option<Duration> {
    // The first open query connection (S1 may have been closed when idle).
    connections.latency(connections.primary(id).unwrap_or(jnana_connections::SessionKey::first(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_raw_status_maps_to_one_state() {
        assert_eq!(derive(&ConnStatus::Connecting, None), ConnState::Connecting);
        assert_eq!(derive(&ConnStatus::Connecting, Some(Link::Reconnecting)), ConnState::Reconnecting);
        assert_eq!(derive(&ConnStatus::Connected, Some(Link::Connected)), ConnState::Connected);
        assert_eq!(derive(&ConnStatus::Connected, Some(Link::Lost)), ConnState::Lost);
        // A silent tunnel's state: not green, in words, warning's colour.
        assert_eq!(ConnState::NotAnswering.words(), "Not answering");
        assert!(ConnState::NotAnswering.is_not_answering() && !ConnState::NotAnswering.is_busy());
        assert_eq!(derive(&ConnStatus::Idle, None), ConnState::Idle);
        assert_eq!(derive(&ConnStatus::Failed("no".into()), None), ConnState::Failed("no".into()));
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
