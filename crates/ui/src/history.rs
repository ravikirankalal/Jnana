//! The signal that history was cleared (phase 7, decision 7): Preferences ›
//! History › Clear history… sets it once the store has committed the clear,
//! and whatever shows history (a query tab's suggestions, a terminal's
//! recall) observes it and reloads.
//!
//! ```ignore
//! cx.observe_global::<HistoryCleared>(|this, cx| {
//!     if HistoryCleared::global(cx).covers(this.connection) {
//!         this.reload(cx);
//!     }
//! })
//! .detach();
//! ```

use gpui_kit::{App, Global};
use uuid::Uuid;

/// The last clear: a generation counted from 0 (nothing cleared yet) and
/// which connection's history went (`None`: all of it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryCleared {
    pub generation: u64,
    pub connection: Option<Uuid>,
}

impl Global for HistoryCleared {}

impl HistoryCleared {
    /// The last clear; generation 0 before any.
    pub fn global(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// Whether the last clear took `connection`'s history.
    pub fn covers(&self, connection: Uuid) -> bool {
        self.generation > 0 && self.connection.is_none_or(|c| c == connection)
    }

    /// Records a committed clear of `connection` (`None`: all) and tells
    /// every observer.
    pub fn notify(connection: Option<Uuid>, cx: &mut App) {
        let generation = Self::global(cx).generation + 1;
        cx.set_global(Self { generation, connection });
    }
}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(HistoryCleared::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_covers_its_connection_or_all() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert!(!HistoryCleared::default().covers(a), "nothing cleared yet");
        let one = HistoryCleared { generation: 1, connection: Some(a) };
        assert!(one.covers(a));
        assert!(!one.covers(b));
        assert!(HistoryCleared { generation: 2, connection: None }.covers(b));
    }
}
