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

use super::errors::{AgentError, Code, err};
#[cfg(test)]
use super::tools::is_tool;

/// The MCP protocol version this server speaks.
pub const PROTOCOL: &str = "2025-06-18";
const KNOWN_PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// Jnana isn't there to answer, or agents are off (`jnana_gone`).
pub fn not_running() -> AgentError {
    err(Code::JnanaGone, "Jnana isn't running, or agents are off.").hint("Open Jnana and turn on Preferences › Agents › Let agents connect.")
}
const INSTRUCTIONS: &str = "Jnana is a SQL client for PostgreSQL, MySQL, MariaDB and Oracle. \
First call register { name } with a name for this session: one word ending in Bot (letters and digits, up to 20), e.g. RaviBot; every other tool answers needs_name until you do, and the user sees you by that name. \
Ask the user your questions in your own chat, not in Jnana. \
You work through codemode: write an async arrow function in plain JavaScript; every tool named below is a function of the global jnana with the same arguments and answer (jnana.open_terminal, jnana.run, jnana.describe…), \
codemode.search(words) finds them and codemode.describe(\"jnana.run\") gives their TypeScript types; a refusal throws JnanaError (code, message, hint). Return only what you need: the answer is what your function returns. \
codemode answers completed, paused (a step waits for the user; the run goes on: wait { run } picks it up, stop { run } ends it), error or stopped, with its steps counted and what did not run. One code run per session at a time. \
list_connections, describe, wait, stop and resume are also direct tools. \
In code you work in terminal tabs the user can watch: list_connections, then open_terminal on one, then run statements with run (always say why, in reason: the user reads it above the statement; codemode's reason carries every step). \
Terminals speak the engine's own client: psql meta-commands (\\d, \\dt), mysql (SHOW TABLES, DESCRIBE), SQL*Plus (DESCRIBE). \
You see every saved connection, Production too, and your access is the same on each (access: ask_writes, or read_only where the user marked the connection read only, and there writes are refused). \
Once the user allowed you, you may work on any connection and in any terminal, the user's included, under one set of rules. You run your statements in your own terminal (open_terminal, then run) or in one of the user's (run with its terminal): your reads run at once; each write you run waits for the user's Allow or Deny on one write card, the same on every connection (check says beforehand what a write needs): run answers with status approved, declined or no_answer. The card's Always allow lets your later writes run without asking on every connection, Production too, until the user revokes it (a read-only connection still refuses them). \
Jnana's safety questions (no WHERE, TRUNCATE, a statement that commits by itself, EXPLAIN ANALYZE that runs) never stop your statements: the write card or Always allow writes decides. \
There is no autocommit, on any engine or connection: every write waits for COMMIT. A write of yours is not committed: it stays in your own transaction (the answer says so, next: COMMIT) until you send COMMIT, or ROLLBACK to undo it; Jnana rolls back a transaction left idle. A write the user allows (Allow or Always allow) carries permission to commit it: you never ask to commit, your COMMIT or ROLLBACK of your own writes runs without a card, and a statement that commits by itself (DDL on MySQL and Oracle) is saved at once and is covered by its write's Allow. PostgreSQL statements that can't run inside a transaction (VACUUM, CREATE INDEX CONCURRENTLY, CREATE DATABASE) also take effect at once, and are refused while a transaction is open: COMMIT or ROLLBACK first. While the user has a transaction of their own open in that terminal, your write waits until they commit or roll back. \
PL/SQL blocks, DO blocks and procedure calls are writes too: the same card, and Always allow writes covers them. \
Only when you want the user to run a statement themselves (it waits in their terminal's prompt, the run is theirs, under their rules, not your access; if they don't run it before the wait ends you hear not_run, no_answer), use ask_to_run; \
annotate to point at rows (block \"last\"), and codemode to script several steps in one call: it is the fastest way to work. \
Before writing SQL, describe (up to 20 objects at once), search_objects, search_columns and relations read the catalog, and check says what each statement would need (nothing, or approval on the write card) without running it; terminals and files have short handles (t1, f1) you can pass. explain shows a plan. \
For longer scripts, open_file makes a .sql file the user edits with you: edit_file changes lines (read_file first; the user may type), run_file runs it. \
Name your queries: give name on run, ask_to_run, explain, open_file, edit_file and run_file (one per statement, a list for several): \
a short, sentence-case name that says what the query finds or changes, like \"Failed payments this week\". Jnana writes it above the query as a -- jnana: comment, \
so the user finds your queries by name. A statement you leave unnamed gets Jnana's own name (named_by: jnana); more names than statements are refused (names_extra). A name the user gave a query is kept (\"kept the user's name\"), as is any other comment above it (\"kept the existing comment\"). \
read_file and read_terminal return each query's name. \
A transaction of your own (your BEGIN, or a write of yours) is yours to end with COMMIT or ROLLBACK (opened_by: agent, next: COMMIT). When the answer says waits_for_user (next: wait_transaction), the user commits or rolls back in Jnana: call wait_transaction to learn how it ended. \
An answer's step is that call's number in the Agent page's Activity list, where the user sees it with your reason; refer to it as \"step N\" when you tell the user what you did. \
A status needs_user answer means the user must answer something in Jnana first (needs: allow_client, dialog_open or user_deciding): tell the user, then call again after retry_after_ms. \
While the user is deciding in Jnana (Preferences, any dialog or popover, the palette, or a prompt waiting for them: a write card, a Run box, a question), no action of any agent starts: a call that acts (SQL, reads included; tabs, terminals, files) holds until they are done, then goes on as usual. If its wait (wait_ms) ends first it answers needs_user with needs user_deciding, what is open, and not_run: nothing ran. A run already going on finishes. Reading what you have (read_terminal, read_file, list_tabs, wait, requests) still answers. \
ask_to_run, run (waiting for approval) and wait_transaction take async: true to return a request at once; wait { request } collects it, requests lists yours. \
Every answer about a tab carries connection_state (state, read_only) and transaction (open false when none; null while a statement still runs): read them before your next statement. \
Your first answer, also after a reconnect, carries app_state: your connections, their states, open transactions, your tabs and what waits for the user. \
status not_connected or reconnecting means nothing was sent (not_run); needs password means only the user can give it, needs user_connect that the user stopped the connect. Otherwise your call connects a connection that isn't connected, Production too: just call. \
open_terminal returns your session token: keep it. After a disconnect, calling again resumes your session by itself; in a new MCP connection, resume { session } takes your terminals back (list_tabs with resumable: true if you lost the token). Reuse your terminal: open_terminal gives back the one you have on that connection. Open a second one (new: true) only for parallel work, and close_terminal what you no longer need when you are done. While you work on a connection another agent is refused there (connection_busy), and so are you where another agent works: ask the user to release it, or wait.";

/// The connection to Jnana, opened at the first call.
struct Link {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

/// The socket to Jnana, for the signal handler's goodbye (-1: none yet).
static LINK_FD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// QA Run 11b: an MCP client that ends its server with a signal (SIGTERM,
/// SIGHUP, SIGINT) instead of closing stdin left without a goodbye, so
/// Jnana read a clean leave as a drop and held its session and name for the
/// grace. The handler sends the goodbye line, then exits (only
/// async-signal-safe calls: write and _exit).
extern "C" fn goodbye_on_signal(_: libc::c_int) {
    const LINE: &[u8] = b"{\"goodbye\":true}\n";
    let fd = LINK_FD.load(std::sync::atomic::Ordering::SeqCst);
    if fd >= 0 {
        // SAFETY: write(2) on a raw fd is async-signal-safe.
        unsafe { libc::write(fd, LINE.as_ptr().cast(), LINE.len()) };
    }
    // SAFETY: _exit(2) is async-signal-safe.
    unsafe { libc::_exit(0) };
}

fn goodbye_on_signals() {
    let handler = goodbye_on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        // SAFETY: installing a handler that only calls async-signal-safe functions.
        unsafe { libc::signal(sig, handler) };
    }
}

/// Runs the bridge until stdin closes; the process's exit code.
pub fn run() -> i32 {
    goodbye_on_signals();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut client = String::from("An MCP client");
    let mut link: Option<Link> = None;
    // 14j: the session Jnana gave, sent again with the hello on reconnect.
    let mut session: Option<String> = None;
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
                    forward(&mut link, &client, &mut session, id, tool, args)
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
    // Run 9: the agent closed its MCP connection: Jnana ends its session
    // now, so its name and connections free at once.
    if let Some(mut link) = link {
        let _ = writeln!(link.stream, "{}", goodbye_line()).and_then(|_| link.stream.flush());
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

/// The answer to one message (`None` for a notification). A tool's refusal
/// is a valid result with `isError: true` and its JSON text (phase 14d).
pub fn handle(message: &Value, call: &mut dyn FnMut(&str, &Value) -> Result<Value, AgentError>) -> Option<Value> {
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
                "capabilities": { "tools": {}, "resources": {} },
                "serverInfo": { "name": "jnana", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        // Decision 8: codemode and a few direct tools; no way back.
        "tools/list" => json!({ "tools": super::code::offered_tools() }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error_response(id, -32602, "tools/call needs a name"));
            };
            if !super::code::is_offered(name) {
                return Some(error_response(id, -32602, &format!("unknown tool {name}")));
            }
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call(name, &args) {
                Ok(result) => json!({
                    "content": [{ "type": "text", "text": serde_json::to_string_pretty(&result).unwrap_or_default() }],
                    "isError": false,
                }),
                Err(error) => json!({ "content": [{ "type": "text", "text": error.text() }], "isError": true }),
            }
        }
        // 14f: the catalog as read-only resources.
        "resources/list" => match call("resources_list", &json!({})) {
            Ok(result) => result,
            Err(error) => return Some(error_response(id, -32603, &error.text())),
        },
        "resources/templates/list" => json!({ "resourceTemplates": [{
            "uriTemplate": "jnana://{connection}/table/{object}",
            "name": "Table",
            "description": "One table or view of a connection (as describe): object is schema.name.",
            "mimeType": "application/json",
        }] }),
        "resources/read" => {
            let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                return Some(error_response(id, -32602, "resources/read needs a uri"));
            };
            match call("resource_read", &json!({ "uri": uri })) {
                Ok(result) => result,
                Err(error) => return Some(error_response(id, -32002, &error.text())),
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
fn forward(link: &mut Option<Link>, client: &str, session: &mut Option<String>, id: u64, tool: &str, args: &Value) -> Result<Value, AgentError> {
    let request = json!({ "id": id, "tool": tool, "args": args });
    let mut retried = false;
    let result = loop {
        if link.is_none() {
            // 17g: register as the first call names the agent in the hello,
            // so the first-connection dialog can show it (decision 38).
            let name = (tool == "register").then(|| args.get("name").and_then(Value::as_str)).flatten();
            let (connected, given) = match connect(client, session.as_deref(), name) {
                Ok(c) => c,
                // 14b: the user hasn't allowed this client yet; the dialog is
                // up in Jnana and the next call picks the answer up.
                Err(e) => return super::asks::needs_answer(&e).ok_or(e),
            };
            {
                use std::os::fd::AsRawFd as _;
                LINK_FD.store(connected.stream.as_raw_fd(), std::sync::atomic::Ordering::SeqCst);
            }
            *link = Some(connected);
            if given.is_some() {
                *session = given;
            }
        }
        match exchange(link.as_mut().expect("connected"), &request) {
            Err(Broken(e)) => {
                *link = None;
                // 14b: reconnect (resuming the session) and try once more,
                // only for reads; a statement is never sent twice.
                if retried || !retries(tool) {
                    return Err(e);
                }
                retried = true;
            }
            done => break done,
        }
    };
    let result = result.map_err(|Broken(e)| e).and_then(|reply| answer(&reply));
    // `resume` (and open_terminal) name the session now held: keep it.
    if let Ok(value) = &result
        && let Some(token) = held_session(tool, value)
    {
        *session = Some(token);
    }
    result
}

/// The tools the bridge sends again after a broken link (14b): reads that
/// change nothing. Never a statement, a dialog or a write.
const RETRIED: [&str; 13] = [
    "list_connections",
    "list_tabs",
    "describe",
    "search_objects",
    "search_columns",
    "relations",
    "check",
    "read_terminal",
    "recent_runs",
    "history_search",
    "read_file",
    "requests",
    "resource_read",
];

fn retries(tool: &str) -> bool {
    RETRIED.contains(&tool)
}

/// The session a tool's answer says the client holds now (14j).
fn held_session(tool: &str, value: &Value) -> Option<String> {
    matches!(tool, "resume" | "open_terminal" | "list_tabs").then(|| value.get("session").and_then(Value::as_str).map(str::to_string)).flatten()
}

/// The link broke: the next call connects again.
struct Broken(AgentError);

/// The socket closed under a call (`disconnected`; calling again reconnects).
fn link_broken(message: &str) -> Broken {
    Broken(err(Code::Disconnected, message).hint("call again to reconnect"))
}

/// Connects and says hello, with the session it had (14j): Jnana resumes
/// it when it may, and the next answer carries `resumed`. The link and the
/// session Jnana gave.
fn connect(client: &str, session: Option<&str>, name: Option<&str>) -> Result<(Link, Option<String>), AgentError> {
    let path = super::socket_path().map_err(|_| not_running())?;
    let stream = UnixStream::connect(&path).map_err(|_| not_running())?;
    let reader = BufReader::new(stream.try_clone().map_err(|e| err(Code::JnanaGone, format!("couldn't reach Jnana: {e}")))?);
    let mut link = Link { stream, reader };
    // The user may take a while to answer the approval dialog.
    let hello = exchange(&mut link, &hello_line(client, session, name)).map_err(|Broken(e)| e)?;
    let welcome = answer(&hello)?;
    Ok((link, welcome.get("session").and_then(Value::as_str).map(str::to_string)))
}

/// `{"goodbye": true}`: the bridge's last line to Jnana.
fn goodbye_line() -> Value {
    let mut line = json!({});
    line[super::GOODBYE] = json!(true);
    line
}

/// `{"hello": {"client": …, "session": …, "name": …}}`; no session the
/// first time, and a name only when the first call is `register` (17g).
fn hello_line(client: &str, session: Option<&str>, name: Option<&str>) -> Value {
    let mut hello = json!({ "client": client });
    if let Some(s) = session {
        hello["session"] = json!(s);
    }
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        hello["name"] = json!(n);
    }
    json!({ "hello": hello })
}

/// Writes one line and reads the reply line. Statements may run long; the
/// agent's own client decides how long to wait for a tool.
fn exchange(link: &mut Link, request: &Value) -> Result<Value, Broken> {
    let _ = link.stream.set_read_timeout(Some(Duration::from_secs(60 * 60)));
    writeln!(link.stream, "{request}").and_then(|_| link.stream.flush()).map_err(|_| link_broken("Jnana closed the connection"))?;
    let mut line = String::new();
    match link.reader.read_line(&mut line) {
        Ok(0) | Err(_) => return Err(link_broken("Jnana closed the connection (it quit, agents were turned off, or the user disconnected you)")),
        Ok(_) => {}
    }
    serde_json::from_str(&line).map_err(|e| Broken(err(Code::Internal, format!("bad answer from Jnana: {e}"))))
}

/// Jnana's reply: its result, or its refusal read back into the one shape
/// (the `error` is the refusal's JSON text).
fn answer(reply: &Value) -> Result<Value, AgentError> {
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(AgentError::from_value(reply.get("error").unwrap_or(&Value::Null)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instructions_say_code_blocks_are_writes() {
        // 16 Dec (the user): one write card, code blocks included.
        assert!(INSTRUCTIONS.contains("PL/SQL blocks, DO blocks and procedure calls are writes too"));
        assert!(INSTRUCTIONS.contains("never ask to commit"));
        assert!(!INSTRUCTIONS.contains("read_write"), "no read_write access any more");
        assert!(!INSTRUCTIONS.contains("dry"), "dry run is gone");
    }

    /// The user, 16 Dec: Jnana's safety questions never stop an agent's
    /// statement; board AN: any terminal, the user's included, under one
    /// set of rules, no agent mode; ask_to_run is only for when it wants
    /// the user to run something; no ask_user tool.
    #[test]
    fn the_instructions_put_the_agents_own_terminal_first() {
        assert!(INSTRUCTIONS.contains("never stop your statements:"));
        assert!(INSTRUCTIONS.contains("in any terminal, the user's included, under one set of rules"));
        assert!(INSTRUCTIONS.contains("every write waits for COMMIT"));
        assert!(!INSTRUCTIONS.contains("agent mode") && !INSTRUCTIONS.contains("agent_mode"));
        assert!(INSTRUCTIONS.contains("Only when you want the user to run a statement themselves"));
        assert!(!INSTRUCTIONS.contains("ask_user"));
        assert!(!is_tool("ask_user"), "an old ask_user call gets unknown tool");
        assert!(INSTRUCTIONS.contains("on every connection, Production too"));
    }

    #[test]
    fn the_bridge_speaks_mcp() {
        let mut calls = Vec::new();
        let mut call = |tool: &str, args: &Value| -> Result<Value, AgentError> {
            calls.push((tool.to_string(), args.clone()));
            if tool == "codemode" { Err(super::super::errors::bad_args("reason", "\"reason\" is required")) } else { Ok(json!({ "connections": [] })) }
        };
        let init = handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}), &mut call).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "jnana");
        assert!(init["result"]["instructions"].as_str().unwrap().contains("reason"));
        assert!(init["result"]["instructions"].as_str().unwrap().contains("named_by: jnana"));
        assert!(handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), &mut call).is_none());
        let list = handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}), &mut call).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        // Decision 8: codemode first, then the few direct tools.
        assert!(names.iter().all(|n| is_tool(n)) && !names.contains(&"batch"), "{names:?}");
        assert_eq!(names[0], "codemode");
        let mut offered = names.clone();
        offered.sort();
        let mut want = super::super::code::OFFERED.to_vec();
        want.sort();
        assert_eq!(offered, want);
        let ok = handle(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "list_connections"}}), &mut call).unwrap();
        assert_eq!(ok["result"]["isError"], false);
        let err = handle(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "codemode", "arguments": {"code": "async () => 1"}}}), &mut call).unwrap();
        // Decision 8: a tool that is only a jnana.* function is not offered.
        let direct = handle(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "run"}}), &mut call).unwrap();
        assert_eq!(direct["error"]["code"], -32602);
        assert_eq!(err["result"]["isError"], true);
        // Phase 14d: the refusal is the one shape, as the text content.
        assert_eq!(err["result"]["content"][0]["type"], "text");
        let shape: Value = serde_json::from_str(err["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(shape, json!({ "code": "bad_args", "message": "\"reason\" is required", "hint": "argument: reason" }));
        // The test driver's tools are not here.
        let unknown = handle(&json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "click"}}), &mut call).unwrap();
        assert_eq!(unknown["error"]["code"], -32602);
    }

    #[test]
    fn the_bridges_own_errors_have_codes() {
        let off = not_running();
        assert_eq!(off.code, Code::JnanaGone);
        assert!(off.hint.as_deref().unwrap().contains("Let agents connect"));
        let Broken(broken) = link_broken("Jnana closed the connection");
        assert_eq!(broken.code, Code::Disconnected);
        // Jnana's refusal comes back as it was sent.
        let sent = err(Code::NoTerminal, "you have no terminal open; call open_terminal first");
        let back = answer(&json!({ "id": 1, "ok": false, "error": sent.text() })).unwrap_err();
        assert_eq!(back, sent);
        assert_eq!(answer(&json!({ "ok": false })).unwrap_err().code, Code::Internal);
        assert_eq!(answer(&json!({ "ok": true, "result": { "a": 1 } })).unwrap(), json!({ "a": 1 }));
    }

    #[test]
    fn the_bridge_keeps_its_session_for_the_next_hello() {
        assert_eq!(hello_line("Claude Code", None, None), json!({ "hello": { "client": "Claude Code" } }));
        assert_eq!(hello_line("Claude Code", Some("as_x"), None), json!({ "hello": { "client": "Claude Code", "session": "as_x" } }));
        // 17g: register first names the agent in the hello.
        assert_eq!(hello_line("Claude Code", None, Some("RaviBot")), json!({ "hello": { "client": "Claude Code", "name": "RaviBot" } }));
        assert_eq!(held_session("resume", &json!({ "session": "as_y", "terminals": [] })).as_deref(), Some("as_y"));
        assert_eq!(held_session("open_terminal", &json!({ "session": "as_z" })).as_deref(), Some("as_z"));
        assert_eq!(held_session("run", &json!({ "session": "as_w" })), None, "only tools that name the held session");
    }

    /// 14f: resources/list and resources/read go to Jnana as reads.
    #[test]
    fn the_bridge_serves_resources() {
        let mut asked: Vec<(String, Value)> = Vec::new();
        let mut call = |tool: &str, args: &Value| {
            asked.push((tool.to_string(), args.clone()));
            Ok(json!({ "resources": [] }))
        };
        let init = handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }), &mut call).unwrap();
        assert!(init["result"]["capabilities"]["resources"].is_object());
        let list = handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/list" }), &mut call).unwrap();
        assert_eq!(list["result"]["resources"], json!([]));
        handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": "jnana://shop/schema" } }), &mut call).unwrap();
        let no_uri = handle(&json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": {} }), &mut call).unwrap();
        assert_eq!(no_uri["error"]["code"], json!(-32602));
        assert_eq!(asked, vec![("resources_list".to_string(), json!({})), ("resource_read".to_string(), json!({ "uri": "jnana://shop/schema" }))]);
    }

    /// 14b: after a broken link only reads are sent again, and every one of
    /// them is a real tool.
    #[test]
    fn only_reads_are_retried() {
        for tool in RETRIED {
            assert!(is_tool(tool) || super::super::catalog_tools::RESOURCE_CALLS.contains(&tool), "{tool}");
        }
        for read in ["list_connections", "list_tabs", "describe", "search_objects", "read_terminal"] {
            assert!(retries(read), "{read}");
        }
        for never in ["run", "run_file", "ask_to_run", "batch", "explain", "open_terminal", "edit_file", "save_file", "table_edit", "wait_transaction", "wait", "resume", "stop"] {
            assert!(!retries(never), "{never} is never sent twice");
        }
    }

    /// With no Jnana listening, a call still answers (not_running), and no
    /// retry loops on it.
    #[test]
    fn a_read_with_no_jnana_answers_once() {
        let mut link = None;
        let mut session = None;
        if super::super::socket_path().is_ok_and(|p| !p.exists()) {
            let e = forward(&mut link, "Test", &mut session, 1, "list_connections", &json!({})).unwrap_err();
            assert_eq!(e.code, not_running().code);
        }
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
