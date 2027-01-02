//! Bringing back a tab an agent's call needs that isn't there: a terminal
//! opened for a call that runs in one (`run`, `ask_to_run`, `explain`,
//! `export`), and a closed file or table tab opened again (`read_file`,
//! `edit_file`, `run_file`, the `table_*` tools). The answer says so. Never
//! a tab the user closed while the call ran or waited: that is the user
//! taking it back, and the call answers as it would without it.
//!
//! Not here: opening a terminal (`tools/open.rs`), opening a file or table
//! tab (`file_tools/open.rs`, `workspace/agent_ui.rs`), or what the call
//! then does.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::{App, AppContext as _, AsyncApp, Entity, EntityId, Global};
use jnana_connections::{ConnStatus, ConnectionRegistry};
use jnana_query::QueryTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{AgentError, Code, bad_args, client_gone, err, still_opening, window_gone};
use super::tools::{Res, str_arg};
use super::{ClientId, Hub, Target, handles};

/// The argument (Jnana's own) holding where the closes stood when the call
/// began.
const SINCE: &str = "_since";
/// Set on a batch's steps, which count closes from the batch's start.
pub(super) const BATCH: &str = "_batch";
/// The tools that open a terminal when the agent has none to run in.
const RUNS: [&str; 4] = ["run", "ask_to_run", "explain", "export"];

/// A file or table tab a session has worked with, to open it again.
#[derive(Clone)]
struct Known {
    connection: Uuid,
    path: Option<PathBuf>,
    table: Option<(String, String)>,
    /// The agent's own (it may edit and run it).
    mine: bool,
}

#[derive(Default)]
struct Book {
    /// Counts the tabs closed by the user.
    closes: u64,
    tabs: HashMap<EntityId, u64>,
    terminals: HashMap<EntityId, (u64, Uuid)>,
    /// Where the closes stood when each code run began, by its label.
    runs: HashMap<String, u64>,
    known: HashMap<(String, EntityId), Known>,
}
impl Global for Book {}

/// The user closed a query, file or table tab (or its connection).
pub(crate) fn note_closed_tab(id: EntityId, cx: &mut App) {
    let book = cx.default_global::<Book>();
    book.closes += 1;
    let at = book.closes;
    book.tabs.insert(id, at);
}

/// The user closed a terminal (or its connection).
pub(crate) fn note_closed_terminal(id: EntityId, connection: Uuid, cx: &mut App) {
    let book = cx.default_global::<Book>();
    book.closes += 1;
    let at = book.closes;
    book.terminals.insert(id, (at, connection));
}

/// `args` marked with where the closes stand as the call begins. A request's
/// own run, a code run's step and a batch's step keep the mark of the call
/// that made them.
pub(super) fn mark(args: &Value, cx: &mut App) -> Value {
    let mut args = args.clone();
    let kept = args.get(SINCE).is_some() && ["_request", "_code_step", BATCH].iter().any(|k| args.get(k).is_some());
    if !kept && let Some(o) = args.as_object_mut() {
        o.insert(SINCE.into(), json!(cx.default_global::<Book>().closes));
    }
    args
}

/// Puts the mark of the batch called with `batch` on one of its steps'
/// `args`.
pub(super) fn mark_batch_step(batch: &Value, args: &mut Value) {
    if let (Some(since), Some(o)) = (batch.get(SINCE), args.as_object_mut()) {
        o.insert(SINCE.into(), since.clone());
        o.insert(BATCH.into(), json!(true));
    }
}

/// Code run `run` begins with the call `args`: its steps count closes from
/// here.
pub(super) fn note_run(run: &str, args: &Value, cx: &mut App) {
    if let Some(since) = args.get(SINCE).and_then(Value::as_u64) {
        cx.default_global::<Book>().runs.insert(run.to_string(), since);
    }
}

/// Puts code run `run`'s mark on a step's `args`.
pub(super) fn mark_step(run: &str, args: &mut Value, cx: &App) {
    if let Some(since) = cx.try_global::<Book>().and_then(|b| b.runs.get(run).copied()) {
        args[SINCE] = json!(since);
    }
}

fn since(args: &Value, cx: &mut App) -> u64 {
    args.get(SINCE).and_then(Value::as_u64).unwrap_or_else(|| cx.default_global::<Book>().closes)
}

/// Remembers `file` as a tab `client`'s session has worked with.
pub(super) fn remember(client: ClientId, file: &Entity<QueryTab>, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let Some(token) = hub.read(cx).session_token(client) else { return };
    let mine = hub.read(cx).files(client).contains(file);
    let (connection, path, table) = {
        let tab = file.read(cx);
        let table = tab.home_target().map(|t| (t.schema().to_string(), t.name().to_string()));
        (tab.connection(cx), tab.file_path().map(std::path::Path::to_path_buf), table)
    };
    let Some(connection) = connection else { return };
    if path.is_none() && table.is_none() {
        return;
    }
    let known = cx.default_global::<Book>().known.entry((token, file.entity_id())).or_insert(Known { connection, path: None, table: None, mine: false });
    known.connection = connection;
    known.path = path;
    known.table = table;
    known.mine |= mine;
}

/// What was done for a call before it runs.
pub(super) struct Back {
    /// The arguments to run it with.
    pub args: Value,
    /// Its answer, when it is not to run at all.
    pub answer: Option<Res>,
    /// The field saying what was opened, and what it says.
    note: Option<(&'static str, Value)>,
}

impl Back {
    /// Says on `result` what was opened for it.
    pub(super) fn say(note: &Option<(&'static str, Value)>, result: &mut Res) {
        let Some((key, note)) = note else { return };
        match result {
            Ok(Value::Object(o)) => {
                o.insert((*key).into(), note.clone());
            }
            Ok(_) => {}
            Err(e) => {
                let mut extra = match e.extra.take() {
                    Some(Value::Object(o)) => o,
                    _ => serde_json::Map::new(),
                };
                extra.insert((*key).into(), note.clone());
                e.extra = Some(Value::Object(extra));
            }
        }
    }

    pub(super) fn into_parts(self) -> (Value, Option<Res>, Option<(&'static str, Value)>) {
        (self.args, self.answer, self.note)
    }
}

/// Opens again what `tool` needs and isn't there; `None` when there is
/// nothing to bring back.
pub(super) async fn bring_back(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Option<Back>, AgentError> {
    if RUNS.contains(&tool) {
        return terminal(client, tool, args, t, cx).await;
    }
    if matches!(tool, "read_file" | "edit_file" | "run_file") || super::table_tools::TOOLS.contains(&tool) {
        return file(client, tool, args, t, cx).await;
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Terminals
// ---------------------------------------------------------------------------

/// The connection a call with no terminal of the agent's and none named
/// runs on: the only one the session works on, else the only one connected.
pub(super) fn default_connection(client: ClientId, cx: &mut App) -> Result<Uuid, AgentError> {
    let shown = super::tools::visible(cx);
    let hub = Hub::global(cx).read(cx);
    let token = hub.session_token(client).ok_or_else(client_gone)?;
    let in_files: Vec<Uuid> = hub.files(client).iter().filter_map(|f| f.read(cx).connection(cx)).collect();
    let worked: Vec<_> = shown.iter().filter(|(p, _)| hub.holds(&token, p.id) || in_files.contains(&p.id)).collect();
    if let [one] = worked.as_slice() {
        return Ok(one.0.id);
    }
    let registry = ConnectionRegistry::global(cx).read(cx);
    let connected: Vec<_> = shown.iter().filter(|(p, _)| matches!(registry.status(p.id), ConnStatus::Connected)).collect();
    if worked.is_empty()
        && let [one] = connected.as_slice()
    {
        return Ok(one.0.id);
    }
    let choices = if !worked.is_empty() {
        worked
    } else if !connected.is_empty() {
        connected
    } else {
        shown.iter().collect()
    };
    let names = choices.iter().map(|(p, _)| super::tools::agent_name(p)).collect::<Vec<_>>().join(", ");
    Err(bad_args("connection", format!("you have no terminal open and it isn't clear where this should run: pass connection, one of {names}. Nothing was run.")))
}

async fn terminal(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Option<Back>, AgentError> {
    let named = str_arg(args, "connection").map(str::to_string);
    if args.get("terminal").is_some_and(|v| !v.is_null()) {
        if tool == "run"
            && let Some(connection) = named
        {
            let (profile, _) = cx.update(|cx| super::tools::resolve_connection(&connection, cx))?;
            let (tab, _) = super::tools::runnable_terminal(client, args, t, cx)?;
            if cx.update(|cx| tab.read(cx).connection()) != profile.id {
                return Err(bad_args("connection", format!("that terminal isn't on {}: leave out terminal or connection. Nothing was run.", super::tools::agent_name(&profile))));
            }
        }
        return Ok(None);
    }
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    // ask_to_run goes to the user's terminal in front.
    if tool == "ask_to_run" && cx.update(|cx| ws.read(cx).front_terminal().is_some_and(|tab| tab.read(cx).agent().is_none())) {
        return Ok(None);
    }
    let own = cx.update(|cx| Hub::global(cx).read(cx).terminals(client));
    let connection = match named {
        Some(arg) => cx.update(|cx| super::tools::resolve_connection(&arg, cx))?.0.id,
        None => {
            // A file's statement is planned or exported where the file is.
            let of_file = match args.get("file").filter(|v| !v.is_null()) {
                Some(_) => {
                    let file = super::file_tools::readable_file(client, args, t, cx)?;
                    cx.update(|cx| file.read(cx).connection(cx))
                }
                None => None,
            };
            match of_file {
                Some(c) => c,
                None if !own.is_empty() => return Ok(None),
                None => cx.update(|cx| default_connection(client, cx))?,
            }
        }
    };
    if let Some(tab) = cx.update(|cx| own.iter().rev().find(|tab| tab.read(cx).connection() == connection).cloned()) {
        if own.last() == Some(&tab) {
            return Ok(None);
        }
        let mut with = args.clone();
        with["terminal"] = json!(tab.entity_id().as_u64());
        return Ok(Some(Back { args: with, answer: None, note: None }));
    }
    let (profile, _) = cx.update(|cx| super::tools::resolve_connection(&connection.to_string(), cx))?;
    let name = super::tools::agent_name(&profile);
    let taken_back = cx.update(|cx| {
        let since = since(args, cx);
        let closed: Vec<EntityId> = cx.default_global::<Book>().terminals.iter().filter(|(_, (at, c))| *at > since && *c == connection).map(|(id, _)| *id).collect();
        let hub = Hub::global(cx).read(cx);
        closed.iter().any(|id| hub.handle_of(client, handles::Kind::Terminal, id.as_u64()).is_some())
    });
    if taken_back {
        return Err(super::tools::no_terminal(format!("the user closed your terminal on {name} while this call ran or waited, so none was opened and nothing was run")));
    }
    let open = json!({ "connection": connection.to_string(), "focus": true, "reason": str_arg(args, "reason").unwrap_or("") });
    let opened = super::tools::open_terminal(client, &open, t, cx).await?;
    let adopted = opened["adopted"] == json!(true);
    let how = if adopted { "took over one of your earlier ones" } else { "opened one" };
    let note = json!({
        "terminal": opened["terminal"],
        "handle": opened["handle"],
        "connection": name,
        "adopted": adopted,
        "message": format!("You had no terminal on {name}, so Jnana {how}."),
    });
    let note = Some(("opened_terminal", note));
    let mut with = args.clone();
    with["terminal"] = opened["id"].clone();
    // The user's Esc while it opened: nothing runs.
    let answer = (opened["status"] == json!("stopped")).then(|| {
        let mut out = opened.clone();
        out["not_run"] = json!([str_arg(args, "sql").unwrap_or("")]);
        Ok(out)
    });
    Ok(Some(Back { args: with, answer, note }))
}

// ---------------------------------------------------------------------------
// Files and tables
// ---------------------------------------------------------------------------

/// Whether `key` (a handle, id, path, file name or table) names tab `id`.
fn names(key: &str, id: EntityId, known: &Known, by_handle: Option<u64>) -> bool {
    by_handle == Some(id.as_u64())
        || id.as_u64().to_string() == key
        || known.path.as_ref().is_some_and(|p| p.to_string_lossy() == key || p.file_name().is_some_and(|n| n.to_string_lossy() == key))
        || known.table.as_ref().is_some_and(|(s, n)| n == key || format!("{s}.{n}") == key)
}

/// The closed tab `args.file` names, when it may be opened again: not open
/// now, and not closed while this call ran or waited.
fn closed_tab(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut App) -> Option<(EntityId, Known)> {
    let key = match args.get("file")? {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_string(),
        _ => return None,
    };
    let needs_mine = matches!(tool, "edit_file" | "run_file");
    let ws = t.startup.read(cx).workspace()?;
    let open = ws.read(cx).shared_files(cx);
    let since = since(args, cx);
    let hub = Hub::global(cx).read(cx);
    let token = hub.session_token(client)?;
    let by_handle = hub.resolve_handle(client, handles::Kind::File, &key);
    let mine = hub.files(client);
    // There already: nothing to bring back.
    let here = open.iter().filter(|f| !needs_mine || mine.contains(f)).any(|f| {
        let tab = f.read(cx);
        let known = Known {
            connection: Uuid::nil(),
            path: tab.file_path().map(std::path::Path::to_path_buf),
            table: tab.home_target().map(|t| (t.schema().to_string(), t.name().to_string())),
            mine: false,
        };
        names(&key, f.entity_id(), &known, by_handle) || tab.title().as_ref() == key
    });
    if here {
        return None;
    }
    let book = cx.try_global::<Book>()?;
    let (at, id, known) = book
        .known
        .iter()
        .filter(|((session, id), known)| *session == token && (!needs_mine || known.mine) && names(&key, *id, known, by_handle))
        .filter_map(|((_, id), known)| Some((*book.tabs.get(id)?, *id, known.clone())))
        .max_by_key(|(at, _, _)| *at)?;
    (at <= since).then_some((id, known))
}

async fn file(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Option<Back>, AgentError> {
    let Some((old, known)) = cx.update(|cx| closed_tab(client, tool, args, t, cx)) else { return Ok(None) };
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let connection = known.connection;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    cx.update(|cx| super::check_hold(client, connection, cx))?;
    let (tab, what) = match (&known.table, &known.path) {
        (Some((schema, name)), _) => {
            let table = format!("{schema}.{name}");
            // As open_table: a connection not open is connected for the call.
            let idle = cx.update(|cx| {
                let registry = ConnectionRegistry::global(cx).read(cx);
                !registry.waits_for_keychain(connection)
                    && (super::reconnect::reconnects_for_call(registry, connection)
                        || !registry.is_lost(connection) && matches!(registry.status(connection), ConnStatus::Idle | ConnStatus::Failed(_)) && registry.metadata(connection).is_none())
            });
            if idle && let Some(e) = super::reconnect::connect_for_call(client, connection, &reason, t, cx).await {
                return Err(e);
            }
            if let Some(answer) = cx.update(|cx| super::tools::connection_not_connected(connection, json!([{ "table": table, "why": "not connected: nothing was sent" }]), cx)) {
                return Ok(Some(Back { args: args.clone(), answer: Some(Ok(answer)), note: None }));
            }
            let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
            let note = cx.update(|cx| super::table_tools::run_note(client, args, cx));
            let (tab, _) = cx
                .update_window(t.window, |_, window, cx| {
                    let opened = ws.update(cx, |w, cx| w.open_agent_table(connection, schema, name, &agent, window, cx));
                    if let (Some((tab, _)), Some(note)) = (&opened, note) {
                        tab.update(cx, |f, _| f.set_agent_table_run(note));
                    }
                    opened
                })
                .map_err(window_gone)?
                .ok_or_else(|| err(Code::Disconnected, "the table's tab didn't open (its connection is gone)"))?;
            (tab, table)
        }
        (None, Some(path)) => {
            // Deleted or moved since: the call answers as for no such file.
            if !path.is_file() {
                return Ok(None);
            }
            let tab = cx
                .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, path, window, cx)))
                .map_err(window_gone)?
                .ok_or_else(|| err(Code::Disconnected, "the file didn't open (its connection is gone)"))?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            (tab, name)
        }
        (None, None) => return Ok(None),
    };
    // A table's first query is queued now; the calls that go on to read or
    // query wait for it below.
    cx.update(|cx| super::file_tools::note_agent_opened(tab.entity_id(), cx));
    cx.update(|cx| super::claim_file(client, &tab, cx))?;
    let handle = cx.update(|cx| {
        cx.default_global::<Book>().known.retain(|(_, id), _| *id != old);
        remember(client, &tab, cx);
        Hub::global(cx).update(cx, |h, _| h.rebind_file(client, old.as_u64(), tab.entity_id().as_u64()))
    });
    let (_, ix) = super::file_tools::begin_step(client, &tab, &format!("Opened {what} again"), &reason, "is working in this tab with you.", crate::agent_steps::AgentState::Idle, cx)?;
    super::file_tools::finish(&tab, ix, None, cx);
    let note = json!({
        "handle": handle,
        "file": tab.entity_id().as_u64(),
        "what": what,
        "message": format!("The tab of {what} had been closed, so Jnana opened it again."),
    });
    let mut with = args.clone();
    with["file"] = json!(tab.entity_id().as_u64());
    // Row numbers and ids from the closed tab mean nothing here: nothing is
    // marked, changed or committed on them.
    let answer = matches!(tool, "table_edit" | "table_mark" | "table_commit" | "table_rollback").then(|| {
        let state = cx.update(|cx| super::table_tools::state_json(client, &tab, cx));
        Err(err(
            Code::TabChanged,
            format!("the tab of {what} had been closed, so Jnana opened it again. Nothing was marked, changed, committed or rolled back: the closed tab's rows and changes are not in this one."),
        )
        .hint("table_read, then call again")
        .with(json!({ "tab_state": state })))
    });
    // Never refused as busy for the query that reopening started.
    let answer = match answer {
        None if matches!(tool, "table_query" | "table_read") => super::table_tools::first_query(client, &tab, args, t, cx).await,
        answer => answer,
    };
    Ok(Some(Back { args: with, answer, note: Some(("reopened", note)) }))
}
