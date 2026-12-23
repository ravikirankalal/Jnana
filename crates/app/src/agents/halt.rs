//! Whether a stop came in while an agent's statement was on its way to be
//! sent: after the user's Allow (or with none needed) and before a tab hands
//! it to its connection. The sender takes a ticket when the call begins and
//! asks it once more, with nothing awaited in between, as the last thing
//! before it runs.
//!
//! Not here: cancelling what has been handed over (the tabs), nor keeping it
//! off the wire once it has (`jnana_db`).

use gpui_kit::{App, Entity};
use jnana_db::CodeRunId;
use jnana_query::QueryTab;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};

use super::{ClientId, Hub, Target};

/// What stood when the call began.
pub(super) struct Ticket {
    client: ClientId,
    /// The terminals the call sends from or asked in, with their stops then.
    terminals: Vec<(Entity<TerminalTab>, u64)>,
    run: Option<CodeRunId>,
    file: Option<Entity<QueryTab>>,
}

/// A ticket for a call of `client` with `args` that sends from, or asks
/// in, `terminals`, or runs in `file`.
pub(super) fn ticket(client: ClientId, args: &Value, terminals: &[Entity<TerminalTab>], file: Option<&Entity<QueryTab>>, cx: &App) -> Ticket {
    let run = args.get("_code_step").and_then(|c| c.get("run")).and_then(Value::as_str).and_then(CodeRunId::parse);
    Ticket { client, terminals: terminals.iter().map(|t| (t.clone(), t.read(cx).agent_halts())).collect(), run, file: file.cloned() }
}

impl Ticket {
    /// Why nothing of the call may be sent now; `None`: nothing stopped it.
    pub(super) fn stopped(&self, t: &Target, cx: &App) -> Option<&'static str> {
        let run_stopping = self.run.is_some_and(|id| {
            super::code::run::CodeRuns::try_global(cx).is_some_and(|r| r.read(cx).get(id).is_some_and(|r| r.stopping.is_some()))
        });
        if run_stopping {
            return Some("its code run was stopped");
        }
        if Hub::try_global(cx).is_some_and(|h| h.read(cx).client_name(self.client).is_none()) {
            return Some("its agent disconnected");
        }
        if self.terminals.iter().any(|(tab, was)| tab.read(cx).agent_halts() != *was) {
            return Some("a stop was asked for");
        }
        let workspace = t.startup.read(cx).workspace();
        let Some(workspace) = workspace else { return Some("Jnana's window is closing") };
        let ws = workspace.read(cx);
        let open = ws.terminal_tabs();
        if self.terminals.iter().any(|(tab, _)| !open.contains(tab)) {
            return Some("its terminal was closed");
        }
        if self.file.as_ref().is_some_and(|f| !ws.shared_files(cx).contains(f)) {
            return Some("its tab was closed");
        }
        None
    }
}

/// The answer for a call whose statement was kept back.
pub(super) fn kept_back(why: &str, sql: &str) -> Value {
    json!({
        "status": "cancelled",
        "message": format!("Not sent: {why}. Nothing of this statement reached the server, and it won't be sent later."),
        "not_run": [sql],
    })
}
