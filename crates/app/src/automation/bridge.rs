//! `jnana --mcp`: the MCP server an agent registers (stdio, JSON-RPC 2.0,
//! one message per line). It answers `initialize`, `ping` and `tools/list`
//! itself and forwards each `tools/call` to the running app's socket.
//! Stdout carries only protocol messages; logs go to stderr.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// The MCP protocol version this server speaks.
pub const PROTOCOL: &str = "2025-06-18";
const KNOWN_PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const NOT_RUNNING: &str = "Jnana isn't running with JNANA_AUTOMATION=1";

/// Runs the bridge until stdin closes; the process's exit code. Each
/// `tools/call` runs on its own thread, so a `press escape` reaches the app
/// while a `terminal_send` is still waiting for its run.
pub fn run() -> i32 {
    let stdin = std::io::stdin();
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let next_id = Arc::new(AtomicU64::new(1));
    let write = |out: &Mutex<std::io::Stdout>, answer: &Value| {
        if let Ok(mut out) = out.lock() {
            let _ = writeln!(out, "{answer}").and_then(|_| out.flush());
        }
    };
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let message = match serde_json::from_str::<Value>(&line) {
            Ok(message) => message,
            Err(e) => {
                write(&out, &error_response(Value::Null, -32700, &format!("parse error: {e}")));
                continue;
            }
        };
        let is_call = message.get("id").is_some() && message.get("method").and_then(Value::as_str) == Some("tools/call");
        let (out, next_id) = (out.clone(), next_id.clone());
        let work = move || {
            let mut call = |tool: &str, args: &Value| forward(next_id.fetch_add(1, Ordering::Relaxed), tool, args);
            if let Some(answer) = handle(&message, &mut call) {
                write(&out, &answer);
            }
        };
        if is_call {
            std::thread::spawn(work);
        } else {
            work();
        }
    }
    0
}

/// The answer to one message (`None` for a notification). `call` runs a
/// tool in the app: its result, or the error to show.
pub fn handle(message: &Value, call: &mut dyn FnMut(&str, &Value) -> Result<Value, String>) -> Option<Value> {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id").cloned();
    let Some(id) = id else {
        // notifications/initialized and the like: nothing to answer.
        return None;
    };
    let Some(method) = method else {
        return Some(error_response(id, -32600, "invalid request: no method"));
    };
    let params = message.get("params").cloned().unwrap_or(json!({}));
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL);
            let version = if KNOWN_PROTOCOLS.contains(&asked) { asked } else { PROTOCOL };
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "jnana", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Drives the running Jnana window (debug build, JNANA_AUTOMATION=1). Start with app_state.",
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error_response(id, -32602, "tools/call needs a name"));
            };
            if !super::TOOLS.contains(&name) {
                return Some(error_response(id, -32602, &format!("unknown tool {name}")));
            }
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call(name, &args) {
                Ok(result) => json!({
                    "content": [{ "type": "text", "text": serde_json::to_string_pretty(&result).unwrap_or_default() }],
                    "isError": false,
                }),
                Err(error) => json!({ "content": [{ "type": "text", "text": error }], "isError": true }),
            }
        }
        other => return Some(error_response(id, -32601, &format!("method not found: {other}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Sends one request to the app and waits for its reply.
fn forward(id: u64, tool: &str, args: &Value) -> Result<Value, String> {
    let path = super::socket_path().map_err(|_| NOT_RUNNING.to_string())?;
    let mut stream = UnixStream::connect(&path).map_err(|_| NOT_RUNNING.to_string())?;
    // terminal_send waits up to its wait_ms, wait_idle up to its
    // timeout_ms; leave room above it.
    let wait = args.get("wait_ms").or_else(|| args.get("timeout_ms")).and_then(Value::as_u64).unwrap_or(30_000);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(wait.saturating_add(60_000))));
    let request = json!({ "id": id, "tool": tool, "args": args });
    writeln!(stream, "{request}").and_then(|_| stream.flush()).map_err(|e| format!("couldn't reach Jnana: {e}"))?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).map_err(|e| format!("no answer from Jnana: {e}"))?;
    if line.trim().is_empty() {
        return Err("Jnana closed the connection".into());
    }
    let reply: Value = serde_json::from_str(&line).map_err(|e| format!("bad answer from Jnana: {e}"))?;
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(reply.get("error").and_then(Value::as_str).unwrap_or("Jnana answered with an error").to_string())
    }
}

/// The tools with their input schemas.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({
        "type": ["integer", "string"],
        "description": "The terminal: its tab id from app_state, its uuid or its title. Default: the terminal in front.",
    });
    vec![
        json!({
            "name": "app_state",
            "description": "The window now: saved connections (id, name, engine, environment, status), the active connection, and each open connection's tabs (id, kind, title, front).",
            "inputSchema": { "type": "object", "properties": {} },
        }),
        json!({
            "name": "add_connection",
            "description": "Saves a connection profile as the connection dialog would (the password goes to the keychain). Returns its id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "engine": { "type": "string", "enum": ["postgres", "mysql", "oracle"] },
                    "host": { "type": "string", "description": "Default localhost." },
                    "port": { "type": "integer", "description": "Default: the engine's port." },
                    "database": { "type": "string", "description": "Database; for Oracle the service name." },
                    "service": { "type": "string", "description": "Oracle service name (same as database)." },
                    "user": { "type": "string" },
                    "password": { "type": "string" },
                    "environment": { "type": "string", "enum": ["production", "staging", "development", "local"] },
                },
                "required": ["name", "engine"],
            },
        }),
        json!({
            "name": "connect",
            "description": "Opens the connection's tab and connects; waits until Connected or Failed (30 s). Returns its status.",
            "inputSchema": {
                "type": "object",
                "properties": { "connection": { "type": "string", "description": "Connection id or name." } },
                "required": ["connection"],
            },
        }),
        json!({
            "name": "new_terminal",
            "description": "Opens a terminal tab on the connection (as ⌃` does) and waits for its session. Returns the terminal's id, title and prompt.",
            "inputSchema": {
                "type": "object",
                "properties": { "connection": { "type": "string", "description": "Connection id or name. Default: the connection in front." } },
            },
        }),
        json!({
            "name": "focus_terminal",
            "description": "Brings the terminal's tab to the front and focuses its prompt, so press reaches it.",
            "inputSchema": {
                "type": "object",
                "properties": { "terminal": terminal },
                "required": ["terminal"],
            },
        }),
        json!({
            "name": "terminal_type",
            "description": "Puts text in the terminal's prompt as if typed, without running it. Returns the input.",
            "inputSchema": {
                "type": "object",
                "properties": { "text": { "type": "string" }, "terminal": terminal },
                "required": ["text"],
            },
        }),
        json!({
            "name": "terminal_send",
            "description": "Shows the text in the prompt for about 400 ms, then presses Enter (a complete input runs; an incomplete one gets a new line). Waits until nothing runs and returns the new blocks, as terminal_read does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "terminal": terminal,
                    "wait_ms": { "type": "integer", "description": "How long to wait for the run (default 30000)." },
                },
                "required": ["text"],
            },
        }),
        json!({
            "name": "terminal_read",
            "description": "Reads the terminal: blocks (id, prompt, input, mark, lines with kind and link, statements, elapsed_ms, finished, from_settings, hidden), the live prompt, input, running, the transaction, the settings changed count and the server pid.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "terminal": terminal,
                    "since_block": { "type": "integer", "description": "Only blocks with a larger id." },
                },
            },
        }),
        json!({
            "name": "terminal_settings",
            "description": "Lists the terminal's settings (key, group, label, value, default, changed, command, read_only), Colour results and the changed count. With open: true it also opens the settings sheet.",
            "inputSchema": {
                "type": "object",
                "properties": { "terminal": terminal.clone(), "open": { "type": "boolean" } },
            },
        }),
        json!({
            "name": "press",
            "description": "Dispatches keystrokes to the focused element, as the keyboard would. Space-separated, e.g. \"ctrl-c\", \"escape\", \"cmd-k\", \"ctrl-`\", \"up\", \"tab\", \"ctrl-r\", \"secondary-l\".",
            "inputSchema": {
                "type": "object",
                "properties": { "keys": { "type": "string" } },
                "required": ["keys"],
            },
        }),
        json!({
            "name": "dispatch_action",
            "description": "Builds the action by name (e.g. \"jnana::OpenPalette\"; a bare name gets jnana::) and dispatches it on the window's focused element.",
            "inputSchema": {
                "type": "object",
                "properties": { "name": { "type": "string" } },
                "required": ["name"],
            },
        }),
        json!({
            "name": "wait_idle",
            "description": "Returns once the terminal is not running, or after timeout_ms (default 30000). Returns timed_out and elapsed_ms.",
            "inputSchema": {
                "type": "object",
                "properties": { "terminal": terminal, "timeout_ms": { "type": "integer" } },
            },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_speaks_mcp() {
        let mut calls = Vec::new();
        let mut call = |tool: &str, args: &Value| -> Result<Value, String> {
            calls.push((tool.to_string(), args.clone()));
            if tool == "press" { Err("no window".into()) } else { Ok(json!({ "blocks": [] })) }
        };
        let init = handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}), &mut call).unwrap();
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL);
        assert_eq!(init["result"]["serverInfo"]["name"], "jnana");
        assert!(handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), &mut call).is_none());
        assert_eq!(handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}), &mut call).unwrap()["result"], json!({}));
        let list = handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}), &mut call).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, super::super::TOOLS);
        let ok = handle(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "terminal_read", "arguments": {"since_block": 2}}}), &mut call).unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert!(ok["result"]["content"][0]["text"].as_str().unwrap().contains("blocks"));
        let err = handle(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "press", "arguments": {"keys": "escape"}}}), &mut call).unwrap();
        assert_eq!((err["result"]["isError"].clone(), err["result"]["content"][0]["text"].clone()), (json!(true), json!("no window")));
        let unknown = handle(&json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "rm"}}), &mut call).unwrap();
        assert_eq!(unknown["error"]["code"], -32602);
        assert_eq!(handle(&json!({"jsonrpc": "2.0", "id": 7, "method": "resources/list"}), &mut call).unwrap()["error"]["code"], -32601);
        for (n, tool) in ["focus_terminal", "terminal_settings", "dispatch_action", "wait_idle"].into_iter().enumerate() {
            let answer = handle(&json!({"jsonrpc": "2.0", "id": 10 + n, "method": "tools/call", "params": {"name": tool, "arguments": {}}}), &mut call).unwrap();
            assert_eq!(answer["result"]["isError"], false, "{tool}");
        }
        drop(call);
        assert_eq!(calls.len(), 6);
        assert_eq!(calls[0], ("terminal_read".to_string(), json!({"since_block": 2})));
    }
}
