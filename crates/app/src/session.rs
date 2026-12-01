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

use gpui_kit::Context;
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

/// The state of `id` now.
pub fn state_of(connections: &Connections, id: Uuid) -> ConnState {
    let status = connections.status(id);
    // While reconnecting, `connection` still returns the session being replaced.
    let has_session = connections.connection(id).is_some();
    derive(&status, has_session, connections.is_lost(id))
}

#[derive(Clone, Debug)]
struct Track {
    state: ConnState,
    since: Instant,
}

/// When each connection's state began, and its last measured round trip.
#[derive(Default)]
pub struct SessionWatch {
    tracks: HashMap<Uuid, Track>,
    latency: HashMap<Uuid, Duration>,
    /// Pings in flight, one per connection.
    pinging: HashMap<Uuid, gpui_kit::Task<()>>,
}

impl SessionWatch {
    /// Notes `id`'s state now; a change restarts its clock. Returns whether
    /// it changed.
    pub fn note(&mut self, id: Uuid, state: ConnState, now: Instant) -> bool {
        match self.tracks.get(&id) {
            Some(t) if t.state == state => false,
            _ => {
                if state != ConnState::Connected {
                    self.latency.remove(&id);
                }
                self.tracks.insert(id, Track { state, since: now });
                true
            }
        }
    }

    /// How long `id` has been in its current state.
    pub fn since(&self, id: Uuid, now: Instant) -> Option<Duration> {
        self.tracks.get(&id).map(|t| now.saturating_duration_since(t.since))
    }

    /// The round trip of the last ping on `id`'s session.
    pub fn latency(&self, id: Uuid) -> Option<Duration> {
        self.latency.get(&id).copied()
    }

    pub fn set_latency(&mut self, id: Uuid, latency: Duration) {
        self.latency.insert(id, latency);
    }

    pub fn forget(&mut self, id: Uuid) {
        self.tracks.remove(&id);
        self.latency.remove(&id);
        self.pinging.remove(&id);
    }

    /// Re-reads `id`'s state; on reaching Connected, pings the session once
    /// to learn its round trip for the tab's tooltip. `T` is the view that
    /// owns the watch, reached back through `watch`.
    pub fn refresh<T: 'static>(
        &mut self,
        id: Uuid,
        cx: &mut Context<T>,
        watch: fn(&mut T) -> &mut SessionWatch,
    ) {
        let connections = Connections::global(cx);
        let state = state_of(connections.read(cx), id);
        let connected = state == ConnState::Connected;
        if !self.note(id, state, Instant::now()) || !connected {
            return;
        }
        let Some(conn) = connections.read(cx).connection(id) else { return };
        let ping = jnana_ui::on_tokio(cx, async move {
            let started = Instant::now();
            conn.check_alive().await.then(|| started.elapsed())
        });
        let task = cx.spawn(async move |this, cx| {
            let measured = ping.await;
            _ = this.update(cx, |this, cx| {
                let watch = watch(this);
                watch.pinging.remove(&id);
                if let Some(latency) = measured {
                    watch.set_latency(id, latency);
                } else {
                    // The ping found the session dead: say so everywhere.
                    Connections::global(cx).update(cx, |c, cx| c.notify_activity(cx));
                }
                cx.notify();
            });
        });
        self.pinging.insert(id, task);
    }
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
        watch.set_latency(id, Duration::from_millis(12));
        assert!(!watch.note(id, ConnState::Connected, t0 + Duration::from_secs(60)));
        assert_eq!(watch.since(id, t0 + Duration::from_secs(90)), Some(Duration::from_secs(90)));
        assert_eq!(watch.latency(id), Some(Duration::from_millis(12)));
        // Lost: a new clock, and the old round trip no longer applies.
        assert!(watch.note(id, ConnState::Lost, t0 + Duration::from_secs(100)));
        assert_eq!(watch.since(id, t0 + Duration::from_secs(220)), Some(Duration::from_secs(120)));
        assert_eq!(watch.latency(id), None);
        watch.forget(id);
        assert_eq!(watch.since(id, t0), None);
    }
}
