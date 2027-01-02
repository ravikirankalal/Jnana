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
    /// The file's connection, when the client held it as the call began.
    held: Option<uuid::Uuid>,
    began: std::time::Instant,
}

/// The code run a call with `args` is a step of.
fn run_of(args: &Value) -> Option<CodeRunId> {
    args.get("_code_step").and_then(|c| c.get("run")).and_then(Value::as_str).and_then(CodeRunId::parse)
}

/// Why run `id` takes no more of its steps: it is stopping, or over. Nothing
/// of it may be sent then, and what of it still waits for the user closes.
fn over(id: CodeRunId, cx: &App) -> Option<&'static str> {
    let runs = super::code::run::CodeRuns::try_global(cx)?;
    match runs.read(cx).get(id) {
        Some(run) if run.stopping.is_some() => Some("its code run was stopped"),
        Some(run) if run.is_live() => None,
        _ => Some("its code run is over"),
    }
}

/// [`over`] for the run of the step `args` is; `None` for a call that is no
/// code run's step. The waits for the user ask it while they wait.
pub(super) fn run_over(args: &Value, cx: &App) -> Option<&'static str> {
    run_of(args).and_then(|id| over(id, cx))
}

/// A ticket for a call of `client` with `args` that sends from, or asks
/// in, `terminals`, or runs in `file`.
pub(super) fn ticket(client: ClientId, args: &Value, terminals: &[Entity<TerminalTab>], file: Option<&Entity<QueryTab>>, cx: &App) -> Ticket {
    let run = run_of(args);
    let held = file.and_then(|f| f.read(cx).connection(cx)).filter(|c| holds(client, *c, cx));
    Ticket { client, terminals: terminals.iter().map(|t| (t.clone(), t.read(cx).agent_halts())).collect(), run, file: file.cloned(), held, began: std::time::Instant::now() }
}

fn holds(client: ClientId, connection: uuid::Uuid, cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|h| h.read(cx).holder(Some(client), connection).is_some_and(|(_, _, mine)| mine))
}

impl Ticket {
    /// Why nothing of the call may be sent now; `None`: nothing stopped it.
    pub(super) fn stopped(&self, t: &Target, cx: &App) -> Option<&'static str> {
        if let Some(why) = self.run.and_then(|id| over(id, cx)) {
            return Some(why);
        }
        if Hub::try_global(cx).is_some_and(|h| h.read(cx).client_name(self.client).is_none()) {
            return Some("its agent disconnected");
        }
        // Before the hold and the tab, which go with it: the plain cause.
        let connections = self
            .terminals
            .iter()
            .map(|(tab, _)| tab.read(cx).connection())
            .chain(self.file.iter().filter_map(|f| f.read(cx).connection(cx)));
        for connection in connections {
            if let Some(gone) = super::closing::gone_since(connection, self.began, cx) {
                return Some(gone.why());
            }
        }
        if self.held.is_some_and(|c| !holds(self.client, c, cx)) {
            return Some("the user released its connection");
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
            return Some("the user closed its tab");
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
