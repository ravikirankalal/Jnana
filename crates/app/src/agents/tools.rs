//! The tools an agent gets (docs/AGENTS.md). Smaller than the debug test
//! driver's on purpose: an agent sees connections and works in its own
//! terminal tabs, within the access Preferences › Agents gives it; it never
//! clicks, types into the user's tabs, reads passwords or changes settings.

use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp, Entity};
use jnana_connections::{ConnStatus, ConnectionRegistry, StatementLog};
use jnana_db::{AgentAccess, ConnectionProfile, Engine};
use jnana_terminal::{Block, TerminalTab};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ClientId, Hub, Target};
use crate::Workspace;

/// The tools, in the order `tools/list` gives them.
pub const TOOLS: [&str; 6] = ["list_connections", "open_terminal", "run", "read_terminal", "stop", "recent_runs"];

const OPEN_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `run` waits for the run to end, by default.
const RUN_WAIT_MS: u64 = 120_000;
/// How long the input shows in the prompt before it runs, so whoever
/// watches can read it.
const SHOW_TEXT: Duration = Duration::from_millis(600);
const POLL: Duration = Duration::from_millis(50);

type Res = Result<Value, String>;

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    match tool {
        "list_connections" => Ok(cx.update(list_connections)),
        "open_terminal" => open_terminal(client, args, t, cx).await,
        "run" => run_input(client, args, t, cx).await,
        "read_terminal" => {
            let tab = cx.update(|cx| own_terminal(client, args, cx))?;
            let since = args.get("since_block").and_then(Value::as_u64);
            Ok(cx.update(|cx| read(&tab, since, cx)))
        }
        "stop" => {
            let tab = cx.update(|cx| own_terminal(client, args, cx))?;
            let running = cx.update(|cx| {
                tab.update(cx, |t, cx| {
                    let running = t.is_running();
                    t.cancel(cx);
                    running
                })
            });
            Ok(json!({ "stopped": running }))
        }
        "recent_runs" => recent_runs(args, cx),
        other => Err(format!("unknown tool {other}")),
    }
}

fn engine_word(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The connections an agent may see: every saved one its access allows.
fn visible(cx: &App) -> Vec<(ConnectionProfile, AgentAccess)> {
    let prefs = &AppPrefs::global(cx).prefs().agents;
    ConnectionRegistry::global(cx)
        .read(cx)
        .profiles()
        .iter()
        .map(|p| (p.clone(), prefs.access_to(p)))
        .filter(|(_, a)| *a != AgentAccess::None)
        .collect()
}

fn list_connections(cx: &mut App) -> Value {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let rows: Vec<Value> = visible(cx)
        .into_iter()
        .map(|(p, access)| {
            let status = match registry.status(p.id) {
                ConnStatus::Idle => "not connected",
                ConnStatus::Connecting => "connecting",
                ConnStatus::Connected => "connected",
                ConnStatus::Failed(_) => "failed",
            };
            json!({
                "id": p.id.to_string(),
                "name": p.name,
                "engine": engine_word(p.engine),
                "database": p.database,
                "environment": p.environment.map(|e| e.label()),
                "access": access.word(),
                "status": status,
            })
        })
        .collect();
    json!({ "connections": rows })
}

/// A connection the agent may use, by id or name.
fn resolve_connection(arg: &str, cx: &App) -> Result<(ConnectionProfile, AgentAccess), String> {
    let shown = visible(cx);
    let found = Uuid::parse_str(arg)
        .ok()
        .and_then(|id| shown.iter().find(|(p, _)| p.id == id))
        .or_else(|| shown.iter().find(|(p, _)| p.name.eq_ignore_ascii_case(arg)));
    found.cloned().ok_or_else(|| format!("no connection {arg} that agents may use; list_connections shows them"))
}

fn workspace(t: &Target, cx: &mut AsyncApp) -> Result<Entity<Workspace>, String> {
    cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(|| "Jnana's window is still opening; try again".to_string())
}

async fn sleep(cx: &mut AsyncApp, d: Duration) {
    cx.background_executor().timer(d).await;
}

async fn open_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let arg = str_arg(args, "connection").ok_or("\"connection\" is required: its name or id from list_connections")?.to_string();
    let ws = workspace(t, cx)?;
    let (profile, access) = cx.update(|cx| resolve_connection(&arg, cx))?;
    let name = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).ok_or("you were disconnected")?;
    let agent = cx
        .update(|cx| AppPrefs::global(cx).prefs().agents.session_for(&name, &profile))
        .ok_or_else(|| format!("agents have no access to {}", profile.name))?;
    let tab = cx
        .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_terminal(profile.id, agent, window, cx)))
        .map_err(|e| format!("Jnana's window is gone: {e}"))?
        .ok_or("the connection is gone")?;
    cx.update(|cx| Hub::global(cx).update(cx, |h, cx| h.add_terminal(client, &tab, cx)));
    let started = Instant::now();
    loop {
        let done = cx.update(|cx| {
            let t = tab.read(cx);
            t.session().is_some() || t.open_error().is_some()
        });
        if done || started.elapsed() > OPEN_TIMEOUT {
            break;
        }
        sleep(cx, Duration::from_millis(100)).await;
    }
    Ok(cx.update(|cx| {
        let t = tab.read(cx);
        json!({
            "terminal": t.title().to_string(),
            "id": tab.entity_id().as_u64(),
            "connection": profile.name,
            "engine": engine_word(profile.engine),
            "access": access.word(),
            "connected": t.session().is_some(),
            "error": t.open_error(),
            "prompt": t.native_prompt(cx),
        })
    }))
}

/// One of the client's own terminals, by `terminal` (id or title); the
/// latest it opened when absent.
fn own_terminal(client: ClientId, args: &Value, cx: &App) -> Result<Entity<TerminalTab>, String> {
    let mine = Hub::global(cx).read(cx).terminals(client);
    if mine.is_empty() {
        return Err("you have no terminal open; call open_terminal first".into());
    }
    match args.get("terminal") {
        None | Some(Value::Null) => Ok(mine.last().cloned().expect("not empty")),
        Some(v) => {
            let key = match v {
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.trim().to_string(),
                other => return Err(format!("\"terminal\" must be an id or a title, not {other}")),
            };
            mine.into_iter()
                .find(|t| t.entity_id().as_u64().to_string() == key || t.read(cx).title().as_ref() == key)
                .ok_or_else(|| format!("no terminal {key} of yours (the user may have closed it)"))
        }
    }
}

async fn run_input(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let sql = args.get("sql").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or("\"sql\" is required")?.to_string();
    let reason = str_arg(args, "reason")
        .ok_or("\"reason\" is required: say in one sentence why you run this. The user reads it above the statement.")?
        .chars()
        .take(300)
        .collect::<String>();
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(RUN_WAIT_MS));
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let (running, connected, last) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.is_running(), t.session().is_some(), t.blocks().last().map_or(0, |b| b.id))
    });
    if running {
        return Err("the terminal is still running; wait for it, or call stop".into());
    }
    if !connected {
        return Err(cx.update(|cx| tab.read(cx).open_error().map(str::to_string)).unwrap_or_else(|| "the terminal isn't connected yet".into()));
    }
    let shown = cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.show_agent_input(&sql, window, cx)));
    shown.map_err(|e| format!("Jnana's window is gone: {e}"))?;
    sleep(cx, SHOW_TEXT).await;
    let started = cx
        .update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.run_for_agent(&sql, &reason, window, cx)))
        .map_err(|e| format!("Jnana's window is gone: {e}"))?;
    if !started {
        return Err("the terminal couldn't run it now (it is busy or waiting for Connect)".into());
    }
    let begun = Instant::now();
    let timed_out = loop {
        if !cx.update(|cx| tab.read(cx).is_running()) {
            break false;
        }
        if begun.elapsed() > wait {
            break true;
        }
        sleep(cx, POLL).await;
    };
    let mut out = cx.update(|cx| read(&tab, Some(last), cx));
    out["timed_out"] = json!(timed_out);
    if cx.update(|cx| tab.read(cx).confirming()) {
        out["waiting_for_user"] = json!("The user is asked to confirm this in Jnana. Call read_terminal later to see what they chose.");
    }
    Ok(out)
}

fn block_json(b: &Block) -> Value {
    json!({
        "block": b.id,
        "input": b.input,
        "reason": b.agent.as_ref().map(|a| a.reason.clone()),
        "status": format!("{:?}", b.mark).to_lowercase(),
        "output": b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"),
        "statements": b.statements,
        "elapsed_ms": b.elapsed.as_millis() as u64,
    })
}

fn read(tab: &Entity<TerminalTab>, since: Option<u64>, cx: &App) -> Value {
    let t = tab.read(cx);
    json!({
        "terminal": t.title().to_string(),
        "id": tab.entity_id().as_u64(),
        "connected": t.session().is_some(),
        "running": t.is_running(),
        "prompt": t.native_prompt(cx),
        "blocks": t.blocks().iter().filter(|b| since.is_none_or(|s| b.id > s)).map(block_json).collect::<Vec<_>>(),
    })
}

/// The latest runs in Result history on connections the agent may see
/// (any author: the user's runs too), newest first.
fn recent_runs(args: &Value, cx: &mut AsyncApp) -> Res {
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20).min(200) as usize;
    let connection = str_arg(args, "connection").map(str::to_string);
    cx.update(|cx| {
        let shown = visible(cx);
        let only = match &connection {
            Some(arg) => Some(resolve_connection(arg, cx)?.0.id),
            None => None,
        };
        let Some(history) = StatementLog::global(cx).read(cx).history() else {
            return Ok(json!({ "runs": [], "note": "Result history is off or not open" }));
        };
        let runs: Vec<Value> = history
            .recent(only, limit * 4)
            .into_iter()
            .filter_map(|e| {
                let (p, _) = shown.iter().find(|(p, _)| p.id == e.connection)?;
                Some(json!({
                    "at": e.at.to_rfc3339(),
                    "connection": p.name,
                    "sql": e.sql,
                    "ok": e.ok,
                    "summary": e.summary,
                    "elapsed_ms": e.elapsed.as_millis() as u64,
                }))
            })
            .take(limit)
            .collect();
        Ok(json!({ "runs": runs }))
    })
}

/// The tools with their input schemas.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({
        "type": ["integer", "string"],
        "description": "One of your terminals: the id or title open_terminal returned. Default: the latest you opened.",
    });
    vec![
        json!({
            "name": "list_connections",
            "description": "The saved connections you may use, with their engine, database, environment, your access there (read_only or read_write) and whether they are connected.",
            "inputSchema": { "type": "object", "properties": {} },
        }),
        json!({
            "name": "open_terminal",
            "description": "Opens a terminal tab for you on a connection, in the user's Jnana window where they can watch it. It speaks the engine's own client (psql, mysql, SQL*Plus). On a read_only connection the session is read-only. Returns its id and title.",
            "inputSchema": {
                "type": "object",
                "properties": { "connection": { "type": "string", "description": "The connection's name or id from list_connections." } },
                "required": ["connection"],
            },
        }),
        json!({
            "name": "run",
            "description": "Runs input in your terminal, as typed at its prompt: SQL statements or the client's commands. Waits until it ends and returns the blocks it made with their output. reason is required: one sentence on why, shown to the user above the input and in Activity. Writes outside your access are refused; on Production the user may be asked to confirm.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sql": { "type": "string", "description": "What to run, with its terminator (; or / on Oracle)." },
                    "reason": { "type": "string", "description": "Why you run it, in one sentence the user will read." },
                    "terminal": terminal,
                    "wait_ms": { "type": "integer", "description": "How long to wait for it (default 120000)." },
                },
                "required": ["sql", "reason"],
            },
        }),
        json!({
            "name": "read_terminal",
            "description": "Reads one of your terminals: its blocks (after since_block when given) with input, reason, status and output, and whether it is running.",
            "inputSchema": {
                "type": "object",
                "properties": { "terminal": terminal, "since_block": { "type": "integer" } },
            },
        }),
        json!({
            "name": "stop",
            "description": "Cancels what your terminal is running.",
            "inputSchema": { "type": "object", "properties": { "terminal": terminal } },
        }),
        json!({
            "name": "recent_runs",
            "description": "The latest runs kept in Result history (the user's and yours) on connections you may use, newest first: when, connection, SQL, outcome.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connection": { "type": "string", "description": "Only this connection's runs (name or id)." },
                    "limit": { "type": "integer", "description": "Default 20, at most 200." },
                },
            },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_schema_and_run_needs_a_reason() {
        let list = tool_list();
        let names: Vec<&str> = list.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, TOOLS);
        let run = list.iter().find(|t| t["name"] == "run").unwrap();
        assert_eq!(run["inputSchema"]["required"], json!(["sql", "reason"]));
        for forbidden in ["click", "type_text", "press", "preferences_set", "add_connection", "screenshot"] {
            assert!(!TOOLS.contains(&forbidden), "{forbidden}");
        }
    }
}
