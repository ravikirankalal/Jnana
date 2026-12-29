//! The automation driver (docs/AUTOMATION.md), debug builds only: an agent
//! operates the running app over a Unix socket while someone watches the
//! window. Off unless the app starts with `JNANA_AUTOMATION=1`.
//!
//! - The app side: a listener thread accepts connections on
//!   `<config dir>/automation.sock` (mode 0600) and reads one JSON request
//!   per line, `{"id": n, "tool": "...", "args": {...}}`. Each request goes
//!   to the UI thread over a channel, runs there against the workspace
//!   ([`tools`]), and its reply goes back on the same line protocol:
//!   `{"id": n, "ok": true, "result": ...}` or `{"id": n, "ok": false,
//!   "error": "..."}`.
//! - The bridge, `jnana --mcp` ([`bridge`]): MCP over stdio, forwarding
//!   each tool call to the socket.

pub mod bridge;
#[cfg(target_os = "macos")]
mod macos;
mod query;
mod tools;
mod ui;
mod views;

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{AnyWindowHandle, App, Entity};
use serde_json::{Value, json};

use crate::Startup;

/// For the headless tests (defect-1 gate): what `terminal_read` says of
/// `tab`'s link (`connected`, `link_state`, `lost_since_ms`, its words).
#[doc(hidden)]
pub fn terminal_read_for_test(tab: &Entity<jnana_terminal::TerminalTab>, cx: &App) -> Value {
    tools::read_terminal_for_test(tab, cx)
}

/// For the headless tests: what `app_state` answers about the window.
#[doc(hidden)]
pub fn app_state_for_test(workspace: &Entity<crate::Workspace>, cx: &App) -> Value {
    tools::state_of(workspace, cx)
}

/// The environment switch that turns the driver on.
pub const ENV: &str = "JNANA_AUTOMATION";

/// The tools the driver answers, in the order `tools/list` gives them.
pub const TOOLS: [&str; 34] = [
    "app_state",
    "add_connection",
    "connect",
    "new_terminal",
    "focus_terminal",
    "terminal_type",
    "terminal_send",
    "terminal_read",
    "terminal_settings",
    "press",
    "dispatch_action",
    "wait_idle",
    // Query tabs.
    "new_query_tab",
    "editor_set",
    "run",
    "query_read",
    "grid_action",
    // The explorer and the inspector.
    "explorer_read",
    "explorer_open",
    "inspector_read",
    "edit_schema",
    // The palette.
    "palette_open",
    "palette_read",
    "palette_pick",
    // Preferences, Activity.
    "preferences_read",
    "preferences_set",
    "activity_read",
    // Generic: what the window draws, clicks, typing, menus, pictures
    // (`windows` lists the windows; the generic tools take `window`).
    "windows",
    "ui_read",
    "click",
    "type_text",
    "menu_read",
    "menu_pick",
    "screenshot",
];

/// `<config dir>/automation.sock` (the config dir honours `JNANA_CONFIG_DIR`).
pub fn socket_path() -> anyhow::Result<PathBuf> {
    Ok(jnana_db::Store::default_dir()?.join("automation.sock"))
}

/// One request read from the socket.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Value,
    pub tool: String,
    pub args: Value,
}

/// Reads one request line; the error is what to reply.
pub fn parse_request(line: &str) -> Result<Request, (Value, String)> {
    let v: Value = serde_json::from_str(line).map_err(|e| (Value::Null, format!("not JSON: {e}")))?;
    let id = v.get("id").cloned().unwrap_or(Value::Null);
    let tool = v.get("tool").and_then(Value::as_str).ok_or_else(|| (id.clone(), "no \"tool\"".to_string()))?.to_string();
    if !TOOLS.contains(&tool.as_str()) {
        return Err((id, format!("unknown tool {tool}; the tools are {}", TOOLS.join(", "))));
    }
    let args = match v.get("args") {
        None | Some(Value::Null) => json!({}),
        Some(a @ Value::Object(_)) => a.clone(),
        Some(_) => return Err((id, "\"args\" must be an object".into())),
    };
    Ok(Request { id, tool, args })
}

/// The reply line for request `id`.
pub fn reply(id: &Value, result: Result<Value, String>) -> Value {
    match result {
        Ok(result) => json!({ "id": id, "ok": true, "result": result }),
        Err(error) => json!({ "id": id, "ok": false, "error": error }),
    }
}

/// The request as the log shows it: the arguments without the password,
/// cut short.
pub fn log_line(request: &Request) -> String {
    let mut args = request.args.clone();
    if let Some(map) = args.as_object_mut() {
        // `"secret": true` marks typed text or a value as one (type_text
        // into a password field).
        let secret = map.get("secret").and_then(Value::as_bool) == Some(true);
        for key in ["password", "secret"] {
            if map.contains_key(key) {
                map.insert(key.into(), json!("…"));
            }
        }
        if secret {
            for key in ["text", "value"] {
                if map.contains_key(key) {
                    map.insert(key.into(), json!("…"));
                }
            }
        }
    }
    let mut short = args.to_string();
    if short.chars().count() > 160 {
        short = short.chars().take(160).collect::<String>() + "…";
    }
    format!("automation: {} {short}", request.tool)
}

/// A request on its way to the UI thread, with where its reply goes.
struct Job {
    request: Request,
    reply: std::sync::mpsc::Sender<Value>,
}

/// What a tool runs against.
#[derive(Clone)]
pub(crate) struct Target {
    pub window: AnyWindowHandle,
    pub startup: Entity<Startup>,
}

/// Starts the driver when `JNANA_AUTOMATION=1`: the socket listener and the
/// UI-thread task that runs the requests.
pub fn start(window: AnyWindowHandle, startup: Entity<Startup>, cx: &mut App) {
    if std::env::var(ENV).as_deref() != Ok("1") {
        return;
    }
    let path = match socket_path() {
        Ok(p) => p,
        Err(e) => {
            log::warn!("automation: no socket path: {e:#}");
            return;
        }
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // A stale socket from a run that didn't quit cleanly.
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            log::warn!("automation: could not listen on {}: {e}", path.display());
            return;
        }
    };
    if let Err(e) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
        log::warn!("automation: could not make {} private: {e}; not listening", path.display());
        let _ = std::fs::remove_file(&path);
        return;
    }
    log::info!("automation: listening on {}", path.display());

    let (tx, mut rx) = mpsc::unbounded::<Job>();
    std::thread::Builder::new()
        .name("automation-listener".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        let tx = tx.clone();
                        let _ = std::thread::Builder::new().name("automation-client".into()).spawn(move || serve(stream, tx));
                    }
                    Err(e) => log::warn!("automation: accept failed: {e}"),
                }
            }
        })
        .ok();

    let target = Target { window, startup };
    cx.spawn(async move |cx| {
        while let Some(job) = rx.next().await {
            let target = target.clone();
            cx.spawn(async move |cx| {
                log::info!("{}", log_line(&job.request));
                let result = tools::run(&job.request.tool, &job.request.args, &target, cx).await;
                if let Err(e) = &result {
                    log::info!("automation: {} failed: {e}", job.request.tool);
                }
                let _ = job.reply.send(reply(&job.request.id, result));
            })
            .detach();
        }
    })
    .detach();

    let quit_path = path.clone();
    cx.on_app_quit(move |_| {
        let _ = std::fs::remove_file(&quit_path);
        async {}
    })
    .detach();
}

/// One client connection: a request per line, a reply per line.
fn serve(stream: UnixStream, tx: mpsc::UnboundedSender<Job>) {
    let Ok(mut writer) = stream.try_clone() else { return };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match parse_request(&line) {
            Err((id, error)) => reply(&id, Err(error)),
            Ok(request) => {
                let id = request.id.clone();
                let (reply_tx, reply_rx) = std::sync::mpsc::channel();
                if tx.unbounded_send(Job { request, reply: reply_tx }).is_err() {
                    reply(&id, Err("Jnana is quitting".into()))
                } else {
                    reply_rx.recv().unwrap_or_else(|_| reply(&id, Err("the request was dropped".into())))
                }
            }
        };
        if writeln!(writer, "{answer}").and_then(|_| writer.flush()).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_read_and_answered() {
        let r = parse_request(r#"{"id": 7, "tool": "terminal_read", "args": {"since_block": 3}}"#).unwrap();
        assert_eq!((r.id.clone(), r.tool.as_str(), r.args["since_block"].as_u64()), (json!(7), "terminal_read", Some(3)));
        assert_eq!(reply(&r.id, Ok(json!({"x": 1}))), json!({"id": 7, "ok": true, "result": {"x": 1}}));
        assert_eq!(reply(&r.id, Err("no".into())), json!({"id": 7, "ok": false, "error": "no"}));
        let bare = parse_request(r#"{"id": 1, "tool": "app_state"}"#).unwrap();
        assert_eq!(bare.args, json!({}));
        let (id, e) = parse_request(r#"{"id": 2, "tool": "format_disk"}"#).unwrap_err();
        assert_eq!(id, json!(2));
        assert!(e.contains("unknown tool"), "{e}");
        assert!(parse_request("not json").is_err());
        assert!(parse_request(r#"{"id": 3, "tool": "press", "args": "ctrl-c"}"#).is_err());
    }

    #[test]
    fn every_documented_tool_is_answered() {
        // Every tool docs/AUTOMATION.md lists, in its order.
        let documented = [
            "app_state", "add_connection", "connect", "new_terminal", "focus_terminal", "terminal_type", "terminal_send",
            "terminal_read", "terminal_settings", "press", "dispatch_action", "wait_idle", "new_query_tab", "editor_set",
            "run", "query_read", "grid_action", "explorer_read", "explorer_open", "inspector_read", "edit_schema", "palette_open",
            "palette_read", "palette_pick", "preferences_read", "preferences_set", "activity_read",
            "windows", "ui_read", "click", "type_text", "menu_read", "menu_pick", "screenshot",
        ];
        assert_eq!(TOOLS, documented);
        for tool in documented {
            let r = parse_request(&format!(r#"{{"id": 1, "tool": "{tool}", "args": {{}}}}"#)).unwrap();
            assert_eq!(r.tool, tool);
        }
        let r = parse_request(r#"{"id": 2, "tool": "wait_idle", "args": {"terminal": 7, "timeout_ms": 500}}"#).unwrap();
        assert_eq!((r.args["terminal"].as_u64(), r.args["timeout_ms"].as_u64()), (Some(7), Some(500)));
        let r = parse_request(r#"{"id": 3, "tool": "grid_action", "args": {"action": "sort", "column": "id", "desc": true}}"#).unwrap();
        assert_eq!((r.args["action"].as_str(), r.args["desc"].as_bool()), (Some("sort"), Some(true)));
        let r = parse_request(r#"{"id": 4, "tool": "click", "args": {"x": 120.5, "y": 40}}"#).unwrap();
        assert_eq!((r.args["x"].as_f64(), r.args["y"].as_f64()), (Some(120.5), Some(40.0)));
    }

    #[test]
    fn the_log_never_holds_the_password() {
        let r = parse_request(r#"{"id": 1, "tool": "add_connection", "args": {"name": "shop", "password": "hunter2"}}"#).unwrap();
        let line = log_line(&r);
        assert!(line.starts_with("automation: add_connection ") && line.contains("shop") && !line.contains("hunter2"), "{line}");
        // Text typed as a secret is not logged either.
        let r = parse_request(r#"{"id": 2, "tool": "type_text", "args": {"text": "hunter2", "secret": true}}"#).unwrap();
        assert!(!log_line(&r).contains("hunter2"), "{}", log_line(&r));
        let r = parse_request(r#"{"id": 3, "tool": "type_text", "args": {"text": "select 1"}}"#).unwrap();
        assert!(log_line(&r).contains("select 1"));
    }
}
