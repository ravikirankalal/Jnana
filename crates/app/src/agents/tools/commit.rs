//! Whose transaction is open in an agent's terminal, and the gate's question
//! about an agent's input there.
//!
//! Not here: the transaction's own answers (`transaction.rs`), the rest of
//! the run answer (`run_answer.rs`), or the approval card (`agents/approval.rs`),
//! which asks for an agent's COMMIT and ROLLBACK like for any write.

use gpui_kit::{App, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::TerminalTab;

/// Whether a transaction that isn't the agent's own is open in `tab` (the
/// user's, or both wrote).
pub(in crate::agents) fn users_txn_open(tab: &Entity<TerminalTab>, cx: &App) -> bool {
    let t = tab.read(cx);
    t.txn(cx).is_some() && t.agent_own_txn().is_none()
}

/// The gate's first question about the agent's `sql` in terminal `tab`
/// (what the terminal would stop at), for the approval card to show.
pub(in crate::agents) fn terminal_question(tab: &Entity<TerminalTab>, sql: &str, cx: &App) -> Option<Vec<jnana_db::Reason>> {
    let t = tab.read(cx);
    let engine = t.engine();
    let registry = ConnectionRegistry::global(cx).read(cx);
    let mode = jnana_db::gate::Mode::of(registry.profile(t.connection())?);
    let mut state = match t.session_key().and_then(|k| registry.txn(k)) {
        Some(x) => jnana_db::gate::GateState {
            epoch: x.epoch,
            txn: Some(x.id),
            open: Some((x.writes.len(), x.uncounted())),
            settings: None,
        },
        None => jnana_db::gate::GateState::idle(jnana_db::Epoch::FIRST),
    };
    // Judged as the run will judge it.
    state.settings = registry.server_settings(t.connection(), t.session_key());
    let statements = jnana_db::sql::split_statements_in(sql, engine, state.settings);
    crate::agents::file_tools::first_confirm(&statements, engine, mode, jnana_db::gate::prefs(), state).map(|(_, r)| r)
}
