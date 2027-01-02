//! The Activity lines of an agent's COMMIT held for the user: once the
//! transaction ends they say how, and the code run's count follows.
//!
//! Not here: what the agent is told of the end (`wait_tools.rs`), or the
//! held answer itself (`file_tools/run_file.rs`, `tools/commit.rs`).

use std::collections::HashMap;

use gpui_kit::{App, Global};
use jnana_connections::{ConnectionRegistry, RegistryEvent, SessionKey, TxnEnding};
use jnana_db::TxnId;
use uuid::Uuid;

use crate::agent_steps::AgentSteps;

/// A line that waits: the transaction it waits for, where it is, and what it
/// says meanwhile.
struct Line {
    txn: TxnId,
    connection: Uuid,
    ix: usize,
    said: &'static str,
}

#[derive(Default)]
struct Held(HashMap<SessionKey, Vec<Line>>);
impl Global for Held {}

/// Line `ix` on `connection` says `said` until the transaction open on `key`
/// ends. With none open there is nothing to wait for.
pub(super) fn waits(key: SessionKey, connection: Uuid, ix: usize, said: &'static str, cx: &mut App) {
    let Some(txn) = ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| t.id) else { return };
    cx.default_global::<Held>().0.entry(key).or_default().push(Line { txn, connection, ix, said });
}

pub(super) fn on_registry(event: &RegistryEvent, cx: &mut App) {
    match event {
        RegistryEvent::TxnEnded(key, ending) => {
            let Some(lines) = cx.default_global::<Held>().0.remove(key) else { return };
            let ended = match ending {
                TxnEnding::Committed(_) => "committed",
                TxnEnding::RolledBack { .. } => "rolled back",
                TxnEnding::Unknown { .. } => "outcome unknown",
            };
            // Who ended it, as `wait_tools` saw (it hears the event first);
            // the agent's own name is the row's already.
            let by = super::wait_tools::last_ended(*key, cx).filter(|e| e.txn == ending.txn()).and_then(|e| match e.ended_by {
                "user" => Some("you".to_string()),
                "jnana" => Some("Jnana".to_string()),
                _ => None,
            });
            let Some(steps) = AgentSteps::try_global(cx) else { return };
            steps.update(cx, |s, cx| {
                for line in lines.into_iter().filter(|l| l.txn == ending.txn()) {
                    s.update(line.connection, line.ix, |e| {
                        if e.outcome.as_deref() == Some(line.said) {
                            e.outcome = Some(ended.into());
                            e.ended_by = by.clone();
                        }
                    }, cx);
                }
            });
        }
        // A session that went takes its lines with it. Looked at after the
        // events already on their way, so an end still to be told is told.
        RegistryEvent::TxnChanged(key) => {
            let key = *key;
            cx.defer(move |cx| {
                let open = ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| t.id);
                if let Some(held) = cx.try_global::<Held>()
                    && held.0.contains_key(&key)
                {
                    let lines = &mut cx.global_mut::<Held>().0;
                    if let Some(l) = lines.get_mut(&key) {
                        l.retain(|l| Some(l.txn) == open);
                        if l.is_empty() {
                            lines.remove(&key);
                        }
                    }
                }
            });
        }
        _ => {}
    }
}
