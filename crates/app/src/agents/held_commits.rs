//! The Activity lines of an agent's COMMIT held for the user: once the
//! transaction ends they say how, and the code run's count follows.
//!
//! Not here: what the agent is told of the end (`wait_tools.rs`), or the
//! held answer itself (`file_tools/run_file.rs`, `tools/commit.rs`).

use std::collections::HashMap;

use gpui_kit::{App, Global};
use jnana_connections::{RegistryEvent, SessionKey, TxnEnding};
use uuid::Uuid;

use crate::agent_steps::AgentSteps;

/// Per session, the lines that wait for its transaction to end: connection,
/// entry, and what the line says meanwhile.
#[derive(Default)]
struct Held(HashMap<SessionKey, Vec<(Uuid, usize, &'static str)>>);
impl Global for Held {}

/// Line `ix` on `connection` says `said` until `key`'s transaction ends.
pub(super) fn waits(key: SessionKey, connection: Uuid, ix: usize, said: &'static str, cx: &mut App) {
    cx.default_global::<Held>().0.entry(key).or_default().push((connection, ix, said));
}

pub(super) fn on_registry(event: &RegistryEvent, cx: &mut App) {
    let RegistryEvent::TxnEnded(key, ending) = event else { return };
    let Some(lines) = cx.default_global::<Held>().0.remove(key) else { return };
    let ended = match ending {
        TxnEnding::Committed(_) => "committed",
        TxnEnding::RolledBack { .. } => "rolled back",
        TxnEnding::Unknown { .. } => "outcome unknown",
    };
    let Some(steps) = AgentSteps::try_global(cx) else { return };
    steps.update(cx, |s, cx| {
        for (connection, ix, said) in lines {
            s.update(connection, ix, |e| {
                if e.outcome.as_deref() == Some(said) {
                    e.outcome = Some(ended.into());
                }
            }, cx);
        }
    });
}
