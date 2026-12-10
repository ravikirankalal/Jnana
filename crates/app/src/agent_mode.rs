//! Agent mode (phase 9, docs/PHASE9.md decision 1): which connections an
//! agent may work on now. Per connection, for this run of Jnana only (never
//! saved). Only state lives here; the tab, the rail and the terminals'
//! switch read it, and the agents' tools ask the user to turn it on.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use gpui_kit::{App, AppContext as _, Entity, Global};
use uuid::Uuid;

/// Who turned agent mode on (QA D9: an agent is told who, and when).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnedOnBy {
    /// The user, with the terminal header's switch.
    UserSwitch,
    /// The user's yes in the dialog an agent's request opened.
    UserYes { agent: String },
    /// Jnana, without asking, by the user's Always allow for this agent.
    AlwaysAllow { agent: String },
}

impl TurnedOnBy {
    /// "the user turned it on at 10:42 with the terminal's switch".
    pub fn sentence(&self, at: SystemTime) -> String {
        let at = jnana_ui::status::clock(at);
        match self {
            TurnedOnBy::UserSwitch => format!("the user turned it on at {at} with the terminal's switch"),
            TurnedOnBy::UserYes { agent } => format!("the user turned it on at {at}, answering yes to {agent}'s request"),
            TurnedOnBy::AlwaysAllow { agent } => {
                format!("Jnana turned it on at {at} without asking, because the user chose Always allow for {agent}")
            }
        }
    }
}

/// The connections in agent mode.
#[derive(Default)]
pub struct AgentMode {
    on: HashSet<Uuid>,
    /// Connections where the user turned agent mode off this run: an
    /// always-allowed agent asks there again (phase 14, Always allow).
    user_off: HashSet<Uuid>,
    /// Who turned each one on, and when.
    turned_on: HashMap<Uuid, (TurnedOnBy, SystemTime)>,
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

    /// Turns agent mode on or off for `connection`; observers follow. On
    /// counts as the user's switch; see [`Self::turn_on_by`].
    pub fn set(connection: Uuid, on: bool, cx: &mut App) {
        if on {
            Self::turn_on_by(connection, TurnedOnBy::UserSwitch, cx);
            return;
        }
        Self::global(cx).update(cx, |m, cx| {
            m.turned_on.remove(&connection);
            if m.on.remove(&connection) {
                cx.notify();
            }
        });
    }

    /// Turns agent mode on for `connection`, remembering who and when
    /// (kept when it was on already).
    pub fn turn_on_by(connection: Uuid, by: TurnedOnBy, cx: &mut App) {
        Self::global(cx).update(cx, |m, cx| {
            m.user_off.remove(&connection);
            if m.on.insert(connection) {
                m.turned_on.insert(connection, (by, SystemTime::now()));
                cx.notify();
            }
        });
    }

    /// Who turned agent mode on for `connection`, and when.
    pub fn turned_on(connection: Uuid, cx: &App) -> Option<(TurnedOnBy, SystemTime)> {
        cx.try_global::<GlobalAgentMode>().and_then(|g| g.0.read(cx).turned_on.get(&connection).cloned())
    }

    /// The user turned agent mode off on `connection` (its switch): until
    /// Jnana quits, or the user turns it on again, an always-allowed agent
    /// gets the dialog there.
    pub fn turn_off_by_user(connection: Uuid, cx: &mut App) {
        Self::set(connection, false, cx);
        Self::global(cx).update(cx, |m, _| {
            m.user_off.insert(connection);
        });
    }

    /// Whether the user turned agent mode off on `connection` this run.
    pub fn turned_off_by_user(connection: Uuid, cx: &App) -> bool {
        cx.try_global::<GlobalAgentMode>().is_some_and(|g| g.0.read(cx).user_off.contains(&connection))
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
            assert!(!AgentMode::turned_off_by_user(a, cx), "Jnana or the agent turning it off isn't the user");
            AgentMode::set(b, true, cx);
            AgentMode::turn_off_by_user(b, cx);
            assert!(!AgentMode::is_on(b, cx) && AgentMode::turned_off_by_user(b, cx));
            AgentMode::set(b, true, cx);
            assert!(!AgentMode::turned_off_by_user(b, cx), "turning it on again clears it");
        });
    }

    /// QA D9: who turned it on, and when, for the agent's answer.
    #[gpui_kit::test]
    fn it_remembers_who_turned_it_on(cx: &mut gpui_kit::TestAppContext) {
        let a = Uuid::new_v4();
        cx.update(|cx| {
            AgentMode::turn_on_by(a, TurnedOnBy::UserYes { agent: "claude".into() }, cx);
            AgentMode::turn_on_by(a, TurnedOnBy::UserSwitch, cx);
            let (by, at) = AgentMode::turned_on(a, cx).expect("recorded");
            assert_eq!(by, TurnedOnBy::UserYes { agent: "claude".into() }, "the first turn-on is the one that counts");
            assert!(by.sentence(at).starts_with("the user turned it on at "));
            assert!(by.sentence(at).ends_with("answering yes to claude's request"));
            AgentMode::set(a, false, cx);
            assert!(AgentMode::turned_on(a, cx).is_none());
        });
    }
}
