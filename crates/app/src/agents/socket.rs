//! The agents socket: binds `agent.sock`, accepts clients and speaks the
//! line protocol with each (listener and client threads, not the UI thread).
//!
//! Not here: running the jobs these threads queue (service.rs), letting a
//! client in (hello.rs), the tools (tools.rs).

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::channel::mpsc;
use serde_json::{Value, json};

use super::errors::{AgentError, Code, err};
use super::{ClientId, bridge, catalog_tools, errors, identity, peer, socket_path, tools};

pub(super) enum Job {
    /// A client introduced itself, with the session it had (14j); the
    /// reply is its id and session, or why not.
    Hello { name: String, path: String, session: Option<String>, peer: HelloPeer, stream: UnixStream, reply: HelloReply },
    Call { client: ClientId, id: Value, tool: String, args: Value, reply: std::sync::mpsc::Sender<Value> },
    /// The client's socket closed. `ended`: its bridge said goodbye first
    /// (the agent closed its MCP connection), so its session ends at once
    /// (Run 9): its name and connections free now, not after the grace.
    Bye { client: ClientId, ended: bool },
}

/// The bridge's last line when the agent closes its MCP connection.
pub(crate) const GOODBYE: &str = "goodbye";

/// 17g: what a hello says of the agent beyond its program: the name it
/// registered when `register` was its first call (the bridge sends it with
/// the hello, decision 38), and the folder Jnana read from its process.
#[derive(Clone, Debug, Default)]
pub(crate) struct HelloPeer {
    pub agent: Option<String>,
    pub folder: Option<std::path::PathBuf>,
}

/// A client let in: its id, its session token, whether it resumed it.
pub(crate) struct Welcome {
    pub client: ClientId,
    pub session: String,
    pub resumed: bool,
}

pub(super) type HelloReply = std::sync::mpsc::Sender<Result<Welcome, AgentError>>;

/// The hello's answer (14j): the session, for the bridge to keep and send
/// again when it reconnects.
fn welcome_line(w: &Welcome) -> Value {
    json!({ "ok": true, "result": { "connected": true, "session": w.session, "resumed": w.resumed } })
}

/// One reply on the socket. A refusal goes as its JSON text (phase 14d),
/// which the bridge passes on as the MCP error result.
pub(super) fn reply_line(id: &Value, result: Result<Value, AgentError>) -> Value {
    match result {
        Ok(result) => json!({ "id": id, "ok": true, "result": result }),
        Err(error) => json!({ "id": id, "ok": false, "error": error.text() }),
    }
}

/// Listens on the socket until `stop` is set (checked between accepts).
pub(super) fn listen(listener: UnixListener, tx: mpsc::UnboundedSender<Job>, stop: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let (tx, stop) = (tx.clone(), stop.clone());
                let _ = std::thread::Builder::new().name("agent-client".into()).spawn(move || serve(stream, tx, stop));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => {
                log::warn!("agents: accept failed: {e}");
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

/// One client: its hello, then a request per line and a reply per line.
fn serve(stream: UnixStream, tx: mpsc::UnboundedSender<Job>, stop: Arc<AtomicBool>) {
    let Ok(mut writer) = stream.try_clone() else { return };
    let Ok(handle) = stream.try_clone() else { return };
    let mut lines = BufReader::new(stream).lines();
    let write = |w: &mut UnixStream, v: &Value| writeln!(w, "{v}").and_then(|_| w.flush()).is_ok();

    // The hello: {"hello": {"client": "Claude Code", "session": "as_…"}}
    // (the session when the bridge reconnects, 14j).
    let Some(Ok(first)) = lines.next() else { return };
    let hello = serde_json::from_str::<Value>(&first).ok();
    let name = hello
        .as_ref()
        .and_then(|v| v.pointer("/hello/client").and_then(Value::as_str).map(bridge::client_name))
        .filter(|n| !n.is_empty());
    let session = hello.as_ref().and_then(|v| v.pointer("/hello/session").and_then(Value::as_str)).map(str::to_string);
    // 17g: {"hello": {"client": "Claude Code", "name": "RaviBot"}} when the
    // agent's first call is register; a name that breaks the rule is left out.
    let agent = hello.as_ref().and_then(|v| v.pointer("/hello/name").and_then(Value::as_str)).map(str::trim).filter(|n| identity::valid_name(n)).map(str::to_string);
    let Some(name) = name else {
        let error = err(Code::Internal, "say hello first: {\"hello\": {\"client\": \"<name>\"}}");
        write(&mut writer, &json!({ "ok": false, "error": error.text() }));
        return;
    };
    let path = peer::program(&writer);
    let peer = HelloPeer { agent, folder: peer::folder(&writer) };
    let (reply, answer) = std::sync::mpsc::channel();
    if tx.unbounded_send(Job::Hello { name, path, session, peer, stream: handle, reply }).is_err() {
        return;
    }
    let client = match answer.recv() {
        Ok(Ok(welcome)) => {
            let client = welcome.client;
            if !write(&mut writer, &welcome_line(&welcome)) {
                let _ = tx.unbounded_send(Job::Bye { client, ended: false });
                return;
            }
            client
        }
        Ok(Err(error)) => {
            write(&mut writer, &json!({ "ok": false, "error": error.text() }));
            return;
        }
        Err(_) => return,
    };

    let mut ended = false;
    for line in lines {
        let Ok(line) = line else { break };
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Err(e) => reply_line(&Value::Null, Err(err(Code::Internal, format!("not JSON: {e}")))),
            Ok(v) if v.get(GOODBYE) == Some(&json!(true)) => {
                ended = true;
                break;
            }
            Ok(v) => {
                let id = v.get("id").cloned().unwrap_or(Value::Null);
                match v.get("tool").and_then(Value::as_str) {
                    Some(tool) if tools::is_tool(tool) || catalog_tools::RESOURCE_CALLS.contains(&tool) => {
                        let args = v.get("args").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
                        let (reply, answer) = std::sync::mpsc::channel();
                        let job = Job::Call { client, id: id.clone(), tool: tool.to_string(), args, reply };
                        if tx.unbounded_send(job).is_err() {
                            break;
                        }
                        answer.recv().unwrap_or_else(|_| reply_line(&id, Err(err(Code::JnanaGone, "the request was dropped"))))
                    }
                    Some(tool) => reply_line(&id, Err(errors::bad_args("tool", format!("unknown tool {tool}")))),
                    None => reply_line(&id, Err(errors::bad_args("tool", "no \"tool\""))),
                }
            }
        };
        if !write(&mut writer, &answer) {
            break;
        }
    }
    let _ = tx.unbounded_send(Job::Bye { client, ended });
}

/// Binds the socket, private to the user; `None` (logged) when it can't.
pub(super) fn bind() -> Option<UnixListener> {
    let path = socket_path().map_err(|e| log::warn!("agents: no socket path: {e:#}")).ok()?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // A stale socket from a run that didn't quit cleanly.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| log::warn!("agents: could not listen on {}: {e}", path.display())).ok()?;
    if let Err(e) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
        log::warn!("agents: could not make {} private: {e}; not listening", path.display());
        let _ = std::fs::remove_file(&path);
        return None;
    }
    log::info!("agents: listening on {}", path.display());
    Some(listener)
}

pub(super) fn unbind() {
    if let Ok(path) = socket_path() {
        let _ = std::fs::remove_file(path);
    }
}
