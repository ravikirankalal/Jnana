//! Agent mode (phase 9, docs/PHASE9.md decision 1): which connections an
//! agent may work on now. Per connection, for this run of Jnana only (never
//! saved). Only state lives here; the tab, the rail and the terminals'
//! switch read it, and the agents' tools ask the user to turn it on.

use std::collections::HashSet;

use gpui_kit::{App, AppContext as _, Entity, Global};
use uuid::Uuid;

/// The connections in agent mode.
#[derive(Default)]
pub struct AgentMode {
    on: HashSet<Uuid>,
}

struct GlobalAgentMode(Entity<AgentMode>);
impl Global for GlobalAgentMode {}

impl AgentMode {
    /// The registry, made on first use.
    pub fn global(cx: &mut App) -> Entity<AgentMode> {
        if let Some(g) = cx.try_global::<GlobalAgentMode>() {
            return g.0.clone();
        }
        let e = cx.new(|_| AgentMode::default());
        cx.set_global(GlobalAgentMode(e.clone()));
        e
    }

    /// Whether `connection` is in agent mode (false before anything turned
    /// one on).
    pub fn is_on(connection: Uuid, cx: &App) -> bool {
        cx.try_global::<GlobalAgentMode>().is_some_and(|g| g.0.read(cx).on.contains(&connection))
    }

    /// The connections in agent mode now.
    pub fn connections(cx: &App) -> Vec<Uuid> {
        cx.try_global::<GlobalAgentMode>().map(|g| g.0.read(cx).on.iter().copied().collect()).unwrap_or_default()
    }

    /// Turns agent mode on or off for `connection`; observers follow.
    pub fn set(connection: Uuid, on: bool, cx: &mut App) {
        let e = Self::global(cx);
        e.update(cx, |m, cx| {
            let changed = if on { m.on.insert(connection) } else { m.on.remove(&connection) };
            if changed {
                cx.notify();
            }
        });
    }

    /// Whether agents may connect at all (Preferences › Agents): the switch
    /// shows only then.
    pub fn available(cx: &App) -> bool {
        cfg!(unix) && jnana_ui::AppPrefs::global(cx).prefs().agents.enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn mode_is_per_connection(cx: &mut gpui_kit::TestAppContext) {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        cx.update(|cx| {
            assert!(!AgentMode::is_on(a, cx));
            AgentMode::set(a, true, cx);
            assert!(AgentMode::is_on(a, cx));
            assert!(!AgentMode::is_on(b, cx));
            AgentMode::set(a, false, cx);
            assert!(AgentMode::connections(cx).is_empty());
        });
    }
}
