//! `jnana --mcp`: the MCP server an agent registers (stdio, JSON-RPC 2.0,
//! one message per line; docs/AGENTS.md). It answers `initialize`, `ping`
//! and `tools/list` itself and forwards each `tools/call` to the running
//! Jnana over `<config dir>/agent.sock`, on one connection for the whole
//! session: the first call introduces the client by the name it gave in
//! `initialize`, and Jnana asks the user whether to allow it. Calls run one
//! at a time. Stdout carries only protocol messages; logs go to stderr.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::{Value, json};

use super::tools::{is_tool, tool_list};

/// The MCP protocol version this server speaks.
pub const PROTOCOL: &str = "2025-06-18";
const KNOWN_PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

pub const NOT_RUNNING: &str = "Jnana isn't running, or agents are off. Open Jnana and turn on Preferences › Agents › Let agents connect.";
const INSTRUCTIONS: &str = "Jnana is a SQL client for PostgreSQL, MySQL, MariaDB and Oracle. You work in terminal tabs the user can watch: \
list_connections, then open_terminal on one, then run statements with run (always say why, in reason: the user reads it above the statement). \
Terminals speak the engine's own client: psql meta-commands (\\d, \\dt), mysql (SHOW TABLES, DESCRIBE), SQL*Plus (DESCRIBE). \
What you may do on each connection is set by the user (access: read_only, ask_writes or read_write); writes outside it are refused. \
With ask_writes, your reads run at once; each write you run is first dry-run (rolled back) and waits for the user's Run it or Don't run: run answers with status approved, declined or no_answer. \
The user shares the terminal with you: read_terminal shows their runs too. Use ask_to_run for anything the user should run themselves, \
annotate to point at rows (block \"last\"), and batch to script several steps in one call: it is the fastest way to work. \
Before writing SQL, describe and search_objects read the catalog; explain shows a plan and dry_run what a write would change. \
For longer scripts, open_file makes a .sql file the user edits with you: edit_file changes lines (read_file first; the user may type), run_file runs it. \
Name every query: name is required on run, batch steps, ask_to_run, explain, dry_run, open_file, edit_file and run_file (one per statement, a list for several): \
a short, sentence-case name that says what the query finds or changes, like \"Failed payments this week\". Jnana writes it above the query as a -- jnana: comment, \
so the user finds your queries by name. A name the user gave a query is kept (\"kept the user's name\"), as is any other comment above it (\"kept the existing comment\"). \
read_file and read_terminal return each query's name.";

/// The connection to Jnana, opened at the first call.
struct Link {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

/// Runs the bridge until stdin closes; the process's exit code.
pub fn run() -> i32 {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut client = String::from("An MCP client");
    let mut link: Option<Link> = None;
    let mut next_id = 1u64;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Err(e) => Some(error_response(Value::Null, -32700, &format!("parse error: {e}"))),
            Ok(message) => {
                if message.get("method").and_then(Value::as_str) == Some("initialize")
                    && let Some(name) = message.pointer("/params/clientInfo/name").and_then(Value::as_str)
                    && !name.trim().is_empty()
                {
                    client = client_name(name);
                }
                let mut call = |tool: &str, args: &Value| {
                    let id = next_id;
                    next_id += 1;
                    forward(&mut link, &client, id, tool, args)
                };
                handle(&message, &mut call)
            }
        };
        if let Some(answer) = answer {
            if writeln!(out, "{answer}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    0
}

/// The name the client gave, as Jnana shows it: "claude-code" reads
/// "Claude Code"; at most 40 characters.
pub fn client_name(raw: &str) -> String {
    let raw = raw.trim();
    let words: Vec<String> = if raw.contains(' ') {
        raw.split_whitespace().map(str::to_string).collect()
    } else {
        raw.split(['-', '_'])
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            })
            .collect()
    };
    let name = words.join(" ");
    name.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// The answer to one message (`None` for a notification).
pub fn handle(message: &Value, call: &mut dyn FnMut(&str, &Value) -> Result<Value, String>) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let Some(method) = message.get("method").and_then(Value::as_str) else {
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
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error_response(id, -32602, "tools/call needs a name"));
            };
            if !is_tool(name) {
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

/// Sends one call to Jnana, connecting (and introducing the client) first
/// when there is no connection; a broken connection is dropped, so the
/// next call connects again.
fn forward(link: &mut Option<Link>, client: &str, id: u64, tool: &str, args: &Value) -> Result<Value, String> {
    if link.is_none() {
        *link = Some(connect(client)?);
    }
    let result = exchange(link.as_mut().expect("connected"), &json!({ "id": id, "tool": tool, "args": args }));
    if let Err(Broken(e)) = &result {
        *link = None;
        return Err(e.clone());
    }
    result.map_err(|Broken(e)| e).and_then(|reply| answer(&reply))
}

struct Broken(String);

fn connect(client: &str) -> Result<Link, String> {
    let path = super::socket_path().map_err(|_| NOT_RUNNING.to_string())?;
    let stream = UnixStream::connect(&path).map_err(|_| NOT_RUNNING.to_string())?;
    let reader = BufReader::new(stream.try_clone().map_err(|e| format!("couldn't reach Jnana: {e}"))?);
    let mut link = Link { stream, reader };
    // The user may take a while to answer the approval dialog.
    let hello = exchange(&mut link, &json!({ "hello": { "client": client } })).map_err(|Broken(e)| e)?;
    answer(&hello)?;
    Ok(link)
}

/// Writes one line and reads the reply line. Statements may run long; the
/// agent's own client decides how long to wait for a tool.
fn exchange(link: &mut Link, request: &Value) -> Result<Value, Broken> {
    let _ = link.stream.set_read_timeout(Some(Duration::from_secs(60 * 60)));
    writeln!(link.stream, "{request}").and_then(|_| link.stream.flush()).map_err(|_| Broken("Jnana closed the connection; call again to reconnect".into()))?;
    let mut line = String::new();
    match link.reader.read_line(&mut line) {
        Ok(0) | Err(_) => return Err(Broken("Jnana closed the connection (it quit, agents were turned off, or the user disconnected you)".into())),
        Ok(_) => {}
    }
    serde_json::from_str(&line).map_err(|e| Broken(format!("bad answer from Jnana: {e}")))
}

fn answer(reply: &Value) -> Result<Value, String> {
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(reply.get("error").and_then(Value::as_str).unwrap_or("Jnana answered with an error").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_speaks_mcp() {
        let mut calls = Vec::new();
        let mut call = |tool: &str, args: &Value| -> Result<Value, String> {
            calls.push((tool.to_string(), args.clone()));
            if tool == "run" { Err("no reason".into()) } else { Ok(json!({ "connections": [] })) }
        };
        let init = handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}), &mut call).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "jnana");
        assert!(init["result"]["instructions"].as_str().unwrap().contains("reason"));
        assert!(init["result"]["instructions"].as_str().unwrap().contains("name is required"));
        assert!(handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), &mut call).is_none());
        let list = handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}), &mut call).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.iter().all(|n| is_tool(n)) && names.contains(&"batch"), "{names:?}");
        assert_eq!(&names[..super::super::tools::TOOLS.len()], super::super::tools::TOOLS);
        let ok = handle(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "list_connections"}}), &mut call).unwrap();
        assert_eq!(ok["result"]["isError"], false);
        let err = handle(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "run", "arguments": {"sql": "select 1"}}}), &mut call).unwrap();
        assert_eq!(err["result"]["isError"], true);
        // The test driver's tools are not here.
        let unknown = handle(&json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "click"}}), &mut call).unwrap();
        assert_eq!(unknown["error"]["code"], -32602);
    }

    #[test]
    fn client_names_read_as_names() {
        assert_eq!(client_name("claude-code"), "Claude Code");
        assert_eq!(client_name("Claude Code"), "Claude Code");
        assert_eq!(client_name("cursor"), "Cursor");
        assert_eq!(client_name("x\u{7}y"), "X\u{7}y".chars().filter(|c| !c.is_control()).collect::<String>());
        assert_eq!(client_name(&"a".repeat(80)).chars().count(), 40);
    }
}
