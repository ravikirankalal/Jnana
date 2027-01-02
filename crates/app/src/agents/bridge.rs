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
One task = one codemode call: put all its queries in one async function, read one result's rows and decide the next query from them, loop over ids or tables, handle an error with try/catch and go on. Call again only when you must think about what came back or ask the user.\n\
First call register { name }: one word ending in Bot (letters and digits, up to 20), e.g. RaviBot; other tools answer needs_name until you do, and the user sees you by that name. \
Ask the user your questions in your own chat, not in Jnana.\n\
You work through codemode: an async arrow function in plain JavaScript; every tool named here is jnana.<name> (jnana.run, jnana.open_table…), and a call that did nothing throws JnanaError (code, message, hint). \
codemode.search(words) and codemode.describe(\"jnana.run\") give functions and their types; codemode.describe(\"code\") has examples. Return only what you need.\n\
Each block of a run has typed `rows` (objects by column) besides its text:\n\
async () => {\n\
  const found = await jnana.run({ connection: \"Shop\", sql: \"select id from orders where status = 'stuck';\", reason: \"Find stuck orders\" });\n\
  const ids = found.blocks[0].rows.map(r => r.id);\n\
  if (ids.length === 0) return \"no stuck orders\";\n\
  const lines = await jnana.run({ sql: `select order_id, count(*) as line_count from order_lines where order_id in (${ids.join(\",\")}) group by order_id;`, reason: \"Count their lines\" });\n\
  return { stuck: ids.length, lines: lines.blocks[0].rows };\n\
}\n\
Pick the tab that fits; the user watches it. \
Table tab (open_table): one table's data, to look at and edit. \
Query tab (open_file): queries kept in a file, to explore, change data or write a migration, saved and run again. \
Terminal tab (run; it opens your terminal when you have none, or use open_terminal): live debugging with the user, for queries you won't need back. The tab you work in comes to the front; one the user closed is opened again by a later call, and the answer says so (opened_terminal, reopened). \
codemode.describe(\"table tab\"), (\"query tab\") and (\"terminal tab\") say more. A table tab may be mid-edit: read tab_state; tab_changed means look again.\n\
Writes: your access is the same on every connection, Production too (ask_writes, or read_only where the user marked it: writes refused), and you may work in any terminal, the user's included, under one set of rules. \
Reads run at once; each write waits for the user's Allow or Deny on one write card (approved, declined, no_answer), and Always allow lets later ones run unasked. \
Jnana's safety questions never stop your statements: the card or Always allow decides. \
PL/SQL blocks, DO blocks and procedure calls are writes too. \
There is no autocommit: every write waits for COMMIT, in your own transaction, until you send COMMIT or ROLLBACK (table tab: table_commit, table_rollback). You never ask to commit: the Allow covers it (DDL on MySQL and Oracle saves at once). \
In a terminal where the user has a transaction open you work in it: plain reads run, everything else, COMMIT and ROLLBACK included, asks them unless they always allow your writes, and ends or joins their changes; BEGIN isn't sent there. \
Only when you want the user to run a statement themselves, use ask_to_run.\n\
Always give reason: the user reads it. Name your queries (name): short, sentence case; Jnana writes it above the query, and names those you leave out (named_by: jnana).\n\
While the user is deciding (a card, a dialog, Preferences) your calls are held; in code a step waits as long as the user takes (codemode answers paused), else past wait_ms they answer needs_user and nothing ran. not_connected or reconnecting: nothing was sent. stop is never held.\n\
Every answer carries `now` (your connections, open transactions and whose, what waits for the user) and `since_last_call` (what the user, you or Jnana did meanwhile, with `by`): read them; don't ask again with list_tabs.\n\
More on demand: codemode.describe(\"writes\"), (\"waiting\"), (\"files\"), (\"sessions\"), (\"code\").";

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

    /// A client cuts them at about 4,090 characters: all of them fit, and
    /// every guide they name is there to read, with what moved out.
    #[test]
    fn the_instructions_fit_and_name_guides_that_exist() {
        assert!(INSTRUCTIONS.chars().count() < 4000, "{}", INSTRUCTIONS.chars().count());
        let guides = super::super::guides::all();
        assert!(INSTRUCTIONS.find("One task = one codemode call").is_some_and(|at| at < 100), "the rule comes first");
        for name in ["table tab", "query tab", "terminal tab", "writes", "waiting", "files", "sessions", "code"] {
            assert!(INSTRUCTIONS.contains(&format!("(\"{name}\")")), "{name} is named");
            assert!(guides.iter().any(|g| g.name == name), "{name} is written");
        }
        let said: String = guides.iter().map(|g| g.text.as_str()).collect();
        for kept in ["wait_transaction", "connection_busy", "names_extra", "resume { session }", "VACUUM", "user_deciding", "app_state"] {
            assert!(said.contains(kept), "{kept} is in a guide");
        }
    }

    /// Answers each `run` with one block of typed rows, as the app's does,
    /// and keeps the SQL sent.
    #[derive(Default)]
    struct Rows {
        sent: std::sync::Mutex<Vec<String>>,
        /// Columns in capitals, as Oracle names them.
        upper: bool,
        /// The check's count doesn't come back.
        no_count: bool,
    }

    impl jnana_codemode::Host for Rows {
        fn call(&self, _: u32, tool: &str, args: Value) -> futures::future::LocalBoxFuture<'_, Result<Value, jnana_codemode::HostError>> {
            use futures::FutureExt as _;
            if tool == "run" {
                self.sent.lock().unwrap().push(args["sql"].as_str().unwrap_or_default().to_string());
            }
            let named = |n: &str| if self.upper { n.to_uppercase() } else { n.to_string() };
            let columns = [jnana_db::Column::new(named("id"), "int4"), jnana_db::Column::new(named("customer_id"), "int4"), jnana_db::Column::new(named("no_date"), "int8")];
            let row: Vec<Option<Box<str>>> = vec![Some("7".into()), Some("9".into()), (!self.no_count).then(|| "0".into())];
            let mut block = json!({ "block": 1, "status": "ok", "rows_changed": 1 });
            super::super::tools::add_rows(&mut block, &columns, std::iter::once(row.as_slice()), 1, false, super::super::tools::MAX_BYTES);
            let answer = json!({ "blocks": [block], "statements": [], "handle": "t1", "objects": [{ "schema": "public", "name": "invoices", "columns": [{ "name": "id", "type": "int4" }] }] });
            async move { Ok(answer) }.boxed_local()
        }
    }

    fn ran(code: &str) -> (Value, Vec<String>) {
        ran_on(code, Rows::default())
    }

    fn ran_on(code: &str, host: Rows) -> (Value, Vec<String>) {
        let tools = ["run", "search_objects", "describe", "open_terminal"].map(|n| jnana_codemode::ToolSpec::new(n, "A tool.", json!({ "type": "object" })));
        let engine = jnana_codemode::Engine::new(jnana_codemode::Api::new(tools.into()), jnana_codemode::Limits::default());
        let finished = engine.run_blocking(code, &host, &jnana_codemode::Interrupt::new());
        let jnana_codemode::RunOutcome::Completed { result, .. } = finished.outcome else { panic!("{code}\n{:?}", finished.outcome) };
        (result, host.sent.into_inner().unwrap())
    }

    /// The instructions' example runs as written: its second query takes the
    /// ids the first one's rows gave.
    #[test]
    fn the_instructions_example_runs_and_chooses_its_second_query_from_the_first() {
        let from = INSTRUCTIONS.find("async () => {").expect("an example");
        let to = from + INSTRUCTIONS[from..].find("\n}\n").expect("its end") + 2;
        let (result, sent) = ran(&INSTRUCTIONS[from..to]);
        assert_eq!(sent.len(), 2);
        assert!(sent[1].contains("order_id in (7)"), "{}", sent[1]);
        assert_eq!(result["stuck"], 1);
    }

    #[test]
    fn the_examples_of_the_code_guide_run() {
        let guide = super::super::guides::all().into_iter().find(|g| g.name == "code").expect("the code guide");
        let examples: Vec<&str> = guide.text.split("```js\n").skip(1).filter_map(|p| p.split_once("\n```").map(|(code, _)| code)).collect();
        assert_eq!(examples.len(), 4);
        for example in examples {
            ran(example);
        }
    }

    /// Oracle's capitals don't break the examples, and the check never says
    /// all is fine without its count.
    #[test]
    fn the_examples_hold_with_oracle_names_and_a_missing_count() {
        let guide = super::super::guides::all().into_iter().find(|g| g.name == "code").expect("the code guide");
        let examples: Vec<&str> = guide.text.split("```js\n").skip(1).filter_map(|p| p.split_once("\n```").map(|(code, _)| code)).collect();
        let upper = || Rows { upper: true, ..Rows::default() };
        let (_, sent) = ran_on(examples[1], upper());
        assert!(sent[1].contains("in (9)"), "{}", sent[1]);
        let (result, _) = ran_on(examples[2], upper());
        assert_eq!(result, "every table is fine");
        let (result, _) = ran_on(examples[2], Rows { no_count: true, ..upper() });
        assert_eq!(result[0]["error"], "the count didn't come back", "{result}");
    }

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
