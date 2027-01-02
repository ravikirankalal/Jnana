//! The state an agent is told with its answers: each run answer's connection
//! and transaction, the answer for a connection nothing can run on, and the
//! `app_state` of a session's first answer. Its child `news` tells where
//! things stand (`now`) and what happened since the previous answer
//! (`since_last_call`).
//!
//! Not here: the words of an open transaction (`tools/transaction.rs`), the
//! answer for a lost or connecting session (`tools.rs`), or running anything.

pub(super) mod news;

use gpui_kit::{App, AsyncApp, Entity};
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileStore};
use jnana_query::QueryTab;
use jnana_terminal::{LinkState, TerminalTab};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::handles::Kind;
use super::tools::Res;
use super::{ClientId, Hub, Target};
use crate::Workspace;

/// Tools whose answers are about a terminal.
const TERMINAL_TOOLS: [&str; 5] = ["run", "ask_to_run", "read_terminal", "stop", "reconnect"];
/// Tools whose answers are about a query file or a table tab.
const FILE_TOOLS: [&str; 8] = ["run_file", "open_table", "table_query", "table_read", "table_edit", "table_mark", "table_commit", "table_rollback"];

/// What a lost session means for writes, never more than Jnana knows.
const LOST_NOTE: &str = "The session is lost: the server rolls back what wasn't committed. A COMMIT, or a statement that commits by itself, sent as it dropped may or may not have taken effect: check before running it again.";
const RUNNING_NOTE: &str = "A statement is still running: whether it leaves a transaction open is known once it ends.";

/// The tab an answer is about.
enum About {
    Terminal(Entity<TerminalTab>),
    File(Entity<QueryTab>),
}

/// Puts `connection_state` and `transaction` on the answer (or refusal) of a
/// tool that runs or reads in a tab. A `transaction` the tool already said
/// stands, except on a lost session.
pub(super) fn stamp(client: ClientId, tool: &str, args: &Value, result: &mut Res, t: &Target, cx: &mut AsyncApp) {
    // A code run's stop or wait answers for its steps, not for one tab.
    if args.get("run").is_some() {
        return;
    }
    let Some(about) = about(client, tool, args, result, t, cx) else { return };
    let (state, transaction) = cx.update(|cx| match &about {
        About::Terminal(tab) => (terminal_state(tab, cx), terminal_transaction(tab, cx)),
        About::File(tab) => match tab.read(cx).connection(cx) {
            Some(connection) => (file_state(tab, connection, cx), file_transaction(tab, connection, cx)),
            None => (Value::Null, Value::Null),
        },
    });
    if state.is_null() {
        return;
    }
    let lost = state["state"] == "lost";
    let fill = |out: &mut Map<String, Value>| {
        out.insert("connection_state".into(), state.clone());
        if lost || out.get("transaction").is_none_or(Value::is_null) {
            out.insert("transaction".into(), transaction.clone());
        }
    };
    match result {
        Ok(Value::Object(out)) => fill(out),
        Ok(_) => {}
        Err(e) => {
            let mut extra = match e.extra.take() {
                Some(Value::Object(o)) => o,
                _ => Map::new(),
            };
            fill(&mut extra);
            e.extra = Some(Value::Object(extra));
        }
    }
}

fn about(client: ClientId, tool: &str, args: &Value, result: &Res, t: &Target, cx: &mut AsyncApp) -> Option<About> {
    let named = |key: &str| args.get(key).filter(|v| !v.is_null());
    let terminal = TERMINAL_TOOLS.contains(&tool);
    if tool == "ask_to_run" {
        return super::collab_tools::ask_target(client, args, t, cx).ok().map(|(tab, _)| About::Terminal(tab));
    }
    // A reconnect of a whole connection is about no one tab.
    if tool == "reconnect" && named("terminal").is_none() && named("connection").is_some() {
        return None;
    }
    if terminal {
        // A named connection with no terminal: the agent's latest there.
        if named("terminal").is_none() && named("connection").is_some() {
            return cx.update(|cx| super::tools::terminal_on(client, args, cx)).ok().map(About::Terminal);
        }
        return super::tools::readable_terminal(client, args, t, cx).ok().map(About::Terminal);
    }
    if !FILE_TOOLS.contains(&tool) {
        return None;
    }
    let file = named("file").cloned().or_else(|| result.as_ref().ok().and_then(|v| v.get("file")).filter(|v| !v.is_null()).cloned())?;
    super::file_tools::readable_file(client, &json!({ "file": file }), t, cx).ok().map(About::File)
}

/// `{name, state, why?, read_only}` of `connection`.
fn state_json(connection: Uuid, state: &str, why: Option<String>, cx: &App) -> Value {
    let profile = ConnectionRegistry::global(cx).read(cx).profile(connection);
    let mut out = json!({
        "name": profile.map(|p| p.display_name()),
        "state": state,
        "read_only": profile.map(|p| p.read_only),
    });
    if let Some(why) = why {
        out["why"] = json!(why);
    }
    out
}

/// The connection's own state, for a file or table tab.
fn connection_word(connection: Uuid, cx: &App) -> (&'static str, Option<String>) {
    let registry = ConnectionRegistry::global(cx).read(cx);
    if registry.connection_lost(connection) {
        return ("lost", None);
    }
    if registry.waits_for_keychain(connection) {
        return ("waiting_for_keychain", None);
    }
    match registry.status(connection) {
        ConnStatus::Connected if registry.tunnel_silent(connection) => ("not_answering", Some(jnana_db::TUNNEL_SILENT.to_string())),
        ConnStatus::Connected => ("connected", None),
        ConnStatus::Connecting => ("connecting", None),
        ConnStatus::Idle => ("not_connected", None),
        ConnStatus::Failed(e) => ("failed", Some(e)),
    }
}

/// The terminal's own link, as `connection_state.state` says it.
fn terminal_word(tab: &TerminalTab, cx: &App) -> (&'static str, Option<String>) {
    let keychain = ConnectionRegistry::global(cx).read(cx).waits_for_keychain(tab.connection());
    match tab.link_state() {
        LinkState::Open if ConnectionRegistry::global(cx).read(cx).tunnel_silent(tab.connection()) => {
            ("not_answering", Some(jnana_db::TUNNEL_SILENT.to_string()))
        }
        LinkState::Open => ("connected", None),
        LinkState::Lost => ("lost", None),
        LinkState::Connecting { .. } | LinkState::Closed if keychain => ("waiting_for_keychain", None),
        LinkState::Connecting { .. } => ("connecting", None),
        LinkState::Closed => ("not_connected", None),
        LinkState::Failed(e) => ("failed", Some(e)),
    }
}

pub(super) fn terminal_state(tab: &Entity<TerminalTab>, cx: &App) -> Value {
    let t = tab.read(cx);
    let (state, why) = terminal_word(t, cx);
    state_json(t.connection(), state, why, cx)
}

/// Whether the file's own session is lost: the one it holds says, whatever
/// another tab's did (a run after a reconnect writes in a live one, and its
/// transaction is open). Holding none, only the whole connection's loss is
/// the file's: another tab's lost session says nothing of it.
fn file_lost(f: &QueryTab, connection: Uuid, cx: &App) -> bool {
    let registry = ConnectionRegistry::global(cx).read(cx);
    match f.session_key(cx).filter(|key| registry.snapshot(*key).is_some()) {
        Some(key) => registry.session_lost(key),
        None => registry.connection_lost(connection),
    }
}

fn file_state(tab: &Entity<QueryTab>, connection: Uuid, cx: &App) -> Value {
    let f = tab.read(cx);
    let (state, why) = match connection_word(connection, cx) {
        // Manual, and its session gone: nothing runs until the user's
        // Reconnect, so it is said now, not when a run is refused.
        _ if f.waits_for_users_reconnect(cx) => ("lost", Some("the tab lost its session and waits for the user's Reconnect".to_string())),
        ("lost", _) if !file_lost(f, connection, cx) => ("connected", None),
        said => said,
    };
    let mut out = state_json(connection, state, why, cx);
    if f.waiting_for().is_some() {
        out["waiting_for_free_connection"] = json!(true);
    }
    out
}

/// The transaction when the session holds none: `{open: false}`, or unknown
/// while a statement still runs, or what a lost session means.
fn none_open(running: bool, lost: bool) -> Value {
    if lost {
        json!({ "open": false, "note": LOST_NOTE })
    } else if running {
        json!({ "open": null, "message": RUNNING_NOTE })
    } else {
        json!({ "open": false })
    }
}

pub(super) fn terminal_transaction(tab: &Entity<TerminalTab>, cx: &App) -> Value {
    let t = tab.read(cx);
    let lost = t.link_state() == LinkState::Lost;
    let open = if lost { None } else { super::tools::transaction_in(t, cx) };
    open.unwrap_or_else(|| none_open(t.is_running(), lost))
}

fn file_transaction(tab: &Entity<QueryTab>, connection: Uuid, cx: &App) -> Value {
    let f = tab.read(cx);
    // A run that waits for a connection has sent nothing a loss could undo.
    let lost = file_lost(f, connection, cx) && !f.is_waiting_for_connection();
    let open = if lost { None } else { super::tools::transaction_of_file(f, cx) };
    open.unwrap_or_else(|| none_open(f.is_running(), lost))
}

/// The answer for a terminal no run can start in, beyond the lost and
/// connecting ones: closed or failed. `None` while it is open, connecting,
/// lost, or waits for the keychain.
pub(super) fn closed_terminal_answer(tab: &Entity<TerminalTab>, sql: &str, cx: &App) -> Option<Value> {
    let t = tab.read(cx);
    let held = t.is_held() && t.session().is_none();
    if !held {
        if ConnectionRegistry::global(cx).read(cx).waits_for_keychain(t.connection()) {
            return None;
        }
        if !matches!(t.link_state(), LinkState::Closed | LinkState::Failed(_)) {
            return None;
        }
    }
    let connection = t.connection();
    let profile = ConnectionRegistry::global(cx).read(cx).profile(connection);
    let name = profile.map(|p| p.display_name()).unwrap_or_default();
    let why = match t.link_state() {
        LinkState::Failed(e) => format!("its connect failed ({e})"),
        _ => "it isn't connected".to_string(),
    };
    let (next, needs) = if jnana_connections::password_prompt::needs_password(connection, cx) {
        ("It needs its password, which only the user gives: ask them to click Connect in that terminal, then run again.", Some("password"))
    } else if t.cancelled_by_user() {
        ("The user cancelled its connect, so Jnana doesn't restart it: ask them to click Connect, then run again.", Some("user_connect"))
    } else if t.stopped_by_user() {
        ("The user stopped its connect, so Jnana doesn't restart it: ask them to click Try again, then run again.", Some("user_connect"))
    } else {
        ("Call reconnect (or open_terminal), then run again.", None)
    };
    let mut out = json!({
        "status": "not_connected",
        "connection": name,
        "terminal": t.title().to_string(),
        "message": format!("{name}: this terminal can't run because {why}. Nothing was sent and nothing will run later. {next}"),
        "not_run": [{ "sql": sql, "why": "not connected: nothing was sent" }],
    });
    if let Some(needs) = needs {
        out["needs"] = json!(needs);
    }
    Some(out)
}

/// The answer for a file's or table's run that can't start: lost or
/// connecting, one that needs its password, or one still waiting to be
/// connected (`reconnect::connect_tab` connects those first). `None` when
/// it is connected, or when the run connects it itself.
pub(super) fn tab_not_connected(tab: &Entity<QueryTab>, not_run: Value, cx: &App) -> Option<Value> {
    let f = tab.read(cx);
    let connection = f.connection(cx)?;
    if let Some(answer) = super::tools::connection_not_connected(connection, not_run.clone(), cx) {
        return Some(answer);
    }
    let (state, _) = connection_word(connection, cx);
    let password = jnana_connections::password_prompt::needs_password(connection, cx);
    // A held tab never opens its own session: it must be released first.
    if state == "connected" || !(password || f.is_held()) {
        return None;
    }
    let name = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
    let (needs, next) = if password {
        (Some("password"), "it needs its password, which only the user gives: ask them to click Connect in Jnana, then call again.")
    } else {
        (None, "call reconnect on it, then call again.")
    };
    let mut out = json!({
        "status": "not_connected",
        "connection": name,
        "message": format!("{name} isn't connected: nothing was sent and nothing will run later. Next: {next}"),
        "not_run": not_run,
    });
    if let Some(needs) = needs {
        out["needs"] = json!(needs);
    }
    Some(out)
}

/// Puts [`app_state`] on the answer or refusal of a session's first call.
pub(super) fn put_app_state(client: ClientId, resumed: bool, result: &mut Res, t: &Target, cx: &mut App) {
    let ws = t.startup.read(cx).workspace();
    let prompt = super::prompts::open_prompt(t, cx);
    let state = app_state(client, resumed, ws, prompt, cx);
    match result {
        Ok(Value::Object(out)) => {
            out.insert("app_state".into(), state);
        }
        Ok(_) => {}
        Err(e) => {
            let mut extra = e.extra.take().unwrap_or_else(|| json!({}));
            extra["app_state"] = state;
            e.extra = Some(extra);
        }
    }
}

/// What a session hears on its first answer (again after a reconnect or a
/// resume): the connections it has to do with, its tabs, and what waits for
/// the user (`prompt`). `resumed`: the answer already lists its tabs.
pub(super) fn app_state(client: ClientId, resumed: bool, ws: Option<Entity<Workspace>>, prompt: Option<Value>, cx: &mut App) -> Value {
    let hub = Hub::global(cx);
    let token = hub.read(cx).session_token(client).unwrap_or_default();
    let terminals = hub.read(cx).terminals(client);
    let files = hub.read(cx).files(client);
    let shared_terminals = ws.as_ref().map(|w| w.read(cx).shared_terminals(cx)).unwrap_or_default();
    let shared_files = ws.as_ref().map(|w| w.read(cx).shared_files(cx)).unwrap_or_default();

    let mut all_terminals = terminals.clone();
    all_terminals.extend(shared_terminals.into_iter().filter(|x| !terminals.contains(x)));
    let mut all_files = files.clone();
    all_files.extend(shared_files.into_iter().filter(|x| !files.contains(x)));

    let profiles: Vec<Uuid> = ProfileStore::try_global(cx).map(|s| s.read(cx).profiles().iter().map(|p| p.id).collect()).unwrap_or_default();
    let mut connections = Vec::new();
    let mut others = 0;
    for id in profiles {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let used = registry.status(id) != ConnStatus::Idle
            || Hub::global(cx).read(cx).holds(&token, id)
            || all_terminals.iter().any(|x| x.read(cx).connection() == id)
            || all_files.iter().any(|x| x.read(cx).connection(cx) == Some(id));
        if !used {
            others += 1;
            continue;
        }
        let (state, why) = connection_word(id, cx);
        let mut entry = state_json(id, state, why, cx);
        entry["id"] = json!(id.to_string());
        // Every open transaction on it, and whose.
        let mut open = Vec::new();
        for tab in all_terminals.iter().filter(|x| x.read(cx).connection() == id) {
            if let Some(txn) = super::tools::transaction_in(tab.read(cx), cx) {
                open.push(json!({ "tab": tab.read(cx).title().to_string(), "yours": terminals.contains(tab), "writes": txn["writes"] }));
            }
        }
        for tab in all_files.iter().filter(|x| x.read(cx).connection(cx) == Some(id)) {
            if let Some(txn) = super::tools::transaction_of(tab.read(cx).session_key(cx), id, cx) {
                open.push(json!({ "tab": tab.read(cx).title().to_string(), "yours": files.contains(tab), "writes": txn["writes"] }));
            }
        }
        if !open.is_empty() {
            entry["open_transactions"] = Value::Array(open);
        }
        connections.push(entry);
    }
    let mut out = json!({ "connections": connections, "other_connections_not_open": others });
    if !resumed {
        let listed: Vec<Value> = terminals
            .iter()
            .map(|tab| {
                let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, Kind::Terminal, tab.entity_id().as_u64()));
                let x = tab.read(cx);
                let mut v = json!({ "handle": handle, "connection_state": terminal_state(tab, cx), "running": x.is_running() });
                if x.awaits_approval() {
                    v["waits_for_user"] = json!("a write card");
                }
                v
            })
            .collect();
        out["your_terminals"] = Value::Array(listed);
        let listed: Vec<Value> = files
            .iter()
            .map(|tab| {
                let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, Kind::File, tab.entity_id().as_u64()));
                let x = tab.read(cx);
                json!({ "handle": handle, "title": x.title().to_string(), "running": x.is_running() })
            })
            .collect();
        out["your_files"] = Value::Array(listed);
    }
    if let Some(prompt) = prompt {
        out["waiting_for_user"] = prompt;
    }
    out
}
