//! AI agents over MCP, in every build (docs/AGENTS.md). Off until the user
//! turns on Preferences › Agents › Let agents connect.
//!
//! - `jnana --mcp` ([`bridge`]) is the MCP server an agent starts. It keeps
//!   one connection to the running Jnana on `<config dir>/agent.sock`
//!   (mode 0600) and introduces the client by the name it gave.
//! - Jnana knows the program on the other end from the operating system
//!   ([`peer`]). A client it doesn't know by name and program is shown to the
//!   user, who allows it or not; allowed clients are kept in Preferences.
//! - Each request runs on the UI thread ([`tools`]): an agent sees the
//!   connections its access allows and works in terminal tabs of its own,
//!   whose sessions carry its name (Activity) and are read-only where its
//!   access is.

mod approval;
mod attention;
pub mod bridge;
mod collab_tools;
pub mod errors;
mod file_tools;
mod names;
mod object_tools;
mod result_tools;
mod table_tools;
mod peer;
pub mod tools;
mod turn_on;

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::{AgentAccess, AllowedClient, Environment};
use jnana_terminal::TerminalTab;
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use crate::Startup;
use errors::{AgentError, Code, err};

/// `<config dir>/agent.sock` (the config dir honours `JNANA_CONFIG_DIR`).
pub fn socket_path() -> anyhow::Result<PathBuf> {
    Ok(jnana_db::Store::default_dir()?.join("agent.sock"))
}

/// A connected client, numbered from 1 for this run of Jnana.
pub type ClientId = u64;

/// What a tool runs against.
#[derive(Clone)]
pub(crate) struct Target {
    pub window: AnyWindowHandle,
    pub startup: Entity<Startup>,
}

// ---------------------------------------------------------------------------
// The hub: the connected clients and their terminals (UI thread)
// ---------------------------------------------------------------------------

struct Client {
    id: ClientId,
    name: String,
    /// A handle on its socket, to disconnect it.
    stream: UnixStream,
    terminals: Vec<WeakEntity<TerminalTab>>,
    /// Files it opened (phase 9b): the tabs carry its strip.
    files: Vec<WeakEntity<jnana_query::QueryTab>>,
}

/// The agents connected now.
#[derive(Default)]
pub struct Hub {
    clients: Vec<Client>,
    next: ClientId,
    /// Set while Jnana listens; setting it to true stops the listener.
    stop: Option<Arc<AtomicBool>>,
}

struct GlobalHub(Entity<Hub>);
impl Global for GlobalHub {}

impl Hub {
    pub fn global(cx: &App) -> Entity<Hub> {
        cx.global::<GlobalHub>().0.clone()
    }

    fn try_global(cx: &App) -> Option<Entity<Hub>> {
        cx.try_global::<GlobalHub>().map(|g| g.0.clone())
    }

    pub fn client_name(&self, id: ClientId) -> Option<String> {
        self.clients.iter().find(|c| c.id == id).map(|c| c.name.clone())
    }

    /// The names of the clients connected now, in the order they came.
    pub fn connected(&self) -> Vec<String> {
        self.clients.iter().map(|c| c.name.clone()).collect()
    }

    pub fn is_connected(&self, name: &str) -> bool {
        self.clients.iter().any(|c| c.name == name)
    }

    /// The client's terminals still open, oldest first.
    pub fn terminals(&self, id: ClientId) -> Vec<Entity<TerminalTab>> {
        self.clients.iter().find(|c| c.id == id).map(|c| c.terminals.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    /// The client's files still open, oldest first.
    pub fn files(&self, id: ClientId) -> Vec<Entity<jnana_query::QueryTab>> {
        self.clients.iter().find(|c| c.id == id).map(|c| c.files.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    pub(crate) fn add_file(&mut self, id: ClientId, tab: &Entity<jnana_query::QueryTab>) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id)
            && !c.files.iter().any(|f| f.entity_id() == tab.entity_id())
        {
            c.files.push(tab.downgrade());
        }
    }

    pub(crate) fn add_terminal(&mut self, id: ClientId, tab: &Entity<TerminalTab>, cx: &mut Context<Self>) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
            c.terminals.push(tab.downgrade());
        }
        tab.update(cx, |t, cx| t.set_agent_connected(true, cx));
        cx.notify();
    }

    fn add(&mut self, name: String, stream: UnixStream, cx: &mut Context<Self>) -> ClientId {
        self.next += 1;
        let id = self.next;
        self.clients.push(Client { id, name, stream, terminals: Vec::new(), files: Vec::new() });
        cx.notify();
        id
    }

    /// The client left (or was disconnected): its terminals stay open for
    /// the user to read, and say it is gone.
    fn remove(&mut self, id: ClientId, cx: &mut Context<Self>) {
        let Some(at) = self.clients.iter().position(|c| c.id == id) else { return };
        let client = self.clients.remove(at);
        let _ = client.stream.shutdown(std::net::Shutdown::Both);
        for tab in client.terminals.iter().filter_map(WeakEntity::upgrade) {
            tab.update(cx, |t, cx| t.set_agent_connected(false, cx));
        }
        for file in client.files.iter().filter_map(WeakEntity::upgrade) {
            file.update(cx, |f, cx| f.set_agent_strip(None, cx));
        }
        cx.notify();
    }

    /// Disconnect, from the status bar or Preferences: every client of
    /// that name.
    pub fn disconnect(&mut self, name: &str, cx: &mut Context<Self>) {
        let ids: Vec<ClientId> = self.clients.iter().filter(|c| c.name == name).map(|c| c.id).collect();
        for id in ids {
            self.remove(id, cx);
        }
    }

    fn disconnect_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ClientId> = self.clients.iter().map(|c| c.id).collect();
        for id in ids {
            self.remove(id, cx);
        }
    }
}

// ---------------------------------------------------------------------------
// The socket (listener and client threads)
// ---------------------------------------------------------------------------

enum Job {
    /// A client introduced itself; the reply is its id, or why not.
    Hello { name: String, path: String, stream: UnixStream, reply: std::sync::mpsc::Sender<Result<ClientId, AgentError>> },
    Call { client: ClientId, id: Value, tool: String, args: Value, reply: std::sync::mpsc::Sender<Value> },
    Bye { client: ClientId },
}

/// One reply on the socket. A refusal goes as its JSON text (phase 14d),
/// which the bridge passes on as the MCP error result.
fn reply_line(id: &Value, result: Result<Value, AgentError>) -> Value {
    match result {
        Ok(result) => json!({ "id": id, "ok": true, "result": result }),
        Err(error) => json!({ "id": id, "ok": false, "error": error.text() }),
    }
}

/// Listens on the socket until `stop` is set (checked between accepts).
fn listen(listener: UnixListener, tx: mpsc::UnboundedSender<Job>, stop: Arc<AtomicBool>) {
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

    // The hello: {"hello": {"client": "Claude Code"}}.
    let Some(Ok(first)) = lines.next() else { return };
    let name = serde_json::from_str::<Value>(&first)
        .ok()
        .and_then(|v| v.pointer("/hello/client").and_then(Value::as_str).map(bridge::client_name))
        .filter(|n| !n.is_empty());
    let Some(name) = name else {
        let error = err(Code::Internal, "say hello first: {\"hello\": {\"client\": \"<name>\"}}");
        write(&mut writer, &json!({ "ok": false, "error": error.text() }));
        return;
    };
    let path = peer::program(&writer);
    let (reply, answer) = std::sync::mpsc::channel();
    if tx.unbounded_send(Job::Hello { name, path, stream: handle, reply }).is_err() {
        return;
    }
    let client = match answer.recv() {
        Ok(Ok(client)) => {
            if !write(&mut writer, &json!({ "ok": true, "result": { "connected": true } })) {
                let _ = tx.unbounded_send(Job::Bye { client });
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
            Ok(v) => {
                let id = v.get("id").cloned().unwrap_or(Value::Null);
                match v.get("tool").and_then(Value::as_str) {
                    Some(tool) if tools::is_tool(tool) => {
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
    let _ = tx.unbounded_send(Job::Bye { client });
}

/// Binds the socket, private to the user; `None` (logged) when it can't.
fn bind() -> Option<UnixListener> {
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

fn unbind() {
    if let Ok(path) = socket_path() {
        let _ = std::fs::remove_file(path);
    }
}

// ---------------------------------------------------------------------------
// Start: follow the preference, run the jobs on the UI thread
// ---------------------------------------------------------------------------

/// Starts the agents service with the window: listens while Preferences ›
/// Agents › Let agents connect is on, and stops (disconnecting every
/// client) when it is turned off.
pub fn start(window: AnyWindowHandle, startup: Entity<Startup>, cx: &mut App) {
    let hub = cx.new(|_| Hub::default());
    cx.set_global(GlobalHub(hub.clone()));
    let (tx, mut rx) = mpsc::unbounded::<Job>();

    let follow = {
        let hub = hub.clone();
        move |cx: &mut App| {
            let enabled = AppPrefs::global(cx).prefs().agents.enabled;
            let listening = hub.read(cx).stop.is_some();
            if enabled && !listening {
                if let Some(listener) = bind() {
                    let stop = Arc::new(AtomicBool::new(false));
                    let (tx, flag) = (tx.clone(), stop.clone());
                    let _ = std::thread::Builder::new().name("agent-listener".into()).spawn(move || listen(listener, tx, flag));
                    hub.update(cx, |h, cx| {
                        h.stop = Some(stop);
                        cx.notify();
                    });
                }
            } else if !enabled && listening {
                hub.update(cx, |h, cx| {
                    if let Some(stop) = h.stop.take() {
                        stop.store(true, Ordering::SeqCst);
                    }
                    h.disconnect_all(cx);
                });
                unbind();
                log::info!("agents: stopped listening");
            }
        }
    };
    follow(cx);
    cx.observe_global::<AppPrefs>(follow).detach();
    // The status bar and the agents' terminals follow the hub.
    cx.observe(&hub, |_, cx| cx.refresh_windows()).detach();

    let target = Target { window, startup };
    cx.spawn(async move |cx| {
        while let Some(job) = rx.next().await {
            match job {
                Job::Hello { name, path, stream, reply } => {
                    let target = target.clone();
                    _ = cx.update(|cx| hello(name, path, stream, reply, &target, cx));
                }
                Job::Call { client, id, tool, args, reply } => {
                    let target = target.clone();
                    cx.spawn(async move |cx| {
                        let known = cx.update(|cx| Hub::try_global(cx).is_some_and(|h| h.read(cx).client_name(client).is_some()));
                        let result = if known {
                            log::info!("agents: client {client} {tool}");
                            tools::run(client, &tool, &args, &target, cx).await
                        } else {
                            Err(errors::client_gone())
                        };
                        let _ = reply.send(reply_line(&id, result));
                    })
                    .detach();
                }
                Job::Bye { client } => {
                    _ = cx.update(|cx| {
                        if let Some(hub) = Hub::try_global(cx) {
                            hub.update(cx, |h, cx| h.remove(client, cx));
                        }
                    });
                }
            }
        }
    })
    .detach();

    cx.on_app_quit(|_| {
        unbind();
        async {}
    })
    .detach();
}

/// A client introduced itself: let it in when the user allowed it before
/// (same name, same program), else ask.
fn hello(name: String, path: String, stream: UnixStream, reply: std::sync::mpsc::Sender<Result<ClientId, AgentError>>, t: &Target, cx: &mut App) {
    let prefs = AppPrefs::global(cx).prefs().agents.clone();
    if !prefs.enabled {
        let _ = reply.send(Err(bridge::not_running()));
        return;
    }
    if prefs.client(&name, &path).is_some() {
        let now = chrono::Utc::now().to_rfc3339();
        let (n, p) = (name.clone(), path.clone());
        AppPrefs::update(cx, move |prefs| {
            if let Some(c) = prefs.agents.clients.iter_mut().find(|c| c.name == n && c.path == p) {
                c.last_seen = Some(now);
            }
        });
        let id = Hub::global(cx).update(cx, |h, cx| h.add(name, stream, cx));
        let _ = reply.send(Ok(id));
        return;
    }
    let shown = t.window.update(cx, |_, window, cx| approval_dialog(name.clone(), path.clone(), stream, reply.clone(), window, cx));
    if shown.is_err() {
        let _ = reply.send(Err(err(Code::JnanaGone, "Jnana's window is closed")));
    }
}

// ---------------------------------------------------------------------------
// The approval dialog (mockup "First connection: allow the client")
// ---------------------------------------------------------------------------

/// The access rows the dialog lists, in the order of Preferences › Agents.
pub fn access_rows(prefs: &jnana_db::AgentPrefs) -> Vec<(Option<Environment>, &'static str, AgentAccess)> {
    [
        (Some(Environment::Production), "Production"),
        (Some(Environment::Staging), "Staging"),
        (Some(Environment::Development), "Development"),
        (Some(Environment::Local), "Local"),
        (None, "No environment set"),
    ]
    .into_iter()
    .map(|(env, label)| (env, label, prefs.access.get(env)))
    .collect()
}

/// An environment's name as Jnana marks it: Production in the danger
/// colour, Staging in the warning colour, the others plain.
pub fn environment_label(env: Option<Environment>, label: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    match env {
        Some(Environment::Production) => div().text_color(theme.danger).font_weight(gpui_kit::FontWeight::SEMIBOLD).child(label).into_any_element(),
        Some(Environment::Staging) => h_flex()
            .child(
                div()
            .px_1p5()
            .rounded(theme.radius)
            .bg(theme.warning.opacity(0.14))
            .text_color(theme.warning)
            .text_xs()
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(label),
            )
            .into_any_element(),
        None => div().text_color(theme.muted_foreground).child(label).into_any_element(),
        _ => div().child(label).into_any_element(),
    }
}

fn approval_dialog(
    name: String,
    path: String,
    stream: UnixStream,
    reply: std::sync::mpsc::Sender<Result<ClientId, AgentError>>,
    window: &mut Window,
    cx: &mut App,
) {
    let width = rems(31.).to_pixels(window.rem_size());
    let pending = Arc::new(parking_lot_free::Once::new((stream, reply)));
    let title: SharedString = format!("Allow {name} to use Jnana?").into();
    let allow_label: SharedString = format!("Allow {name}").into();
    let program: SharedString = if path.is_empty() { "Jnana couldn't read which program this is".into() } else { path.clone().into() };
    window.open_dialog(cx, move |dialog, _, cx| {
        let answer = |allow: bool| {
            let (pending, name, path) = (pending.clone(), name.clone(), path.clone());
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                let Some((stream, reply)) = pending.take() else { return };
                if !allow {
                    let _ = reply.send(Err(err(Code::Declined, format!("The user didn't allow {name} to use Jnana."))));
                    return;
                }
                let client = AllowedClient {
                    name: name.clone(),
                    path: path.clone(),
                    allowed_at: chrono::Utc::now().to_rfc3339(),
                    last_seen: Some(chrono::Utc::now().to_rfc3339()),
                };
                AppPrefs::update(cx, move |p| {
                    p.agents.clients.retain(|c| !(c.name == client.name && c.path == client.path));
                    p.agents.clients.push(client);
                });
                let id = Hub::global(cx).update(cx, |h, cx| h.add(name.clone(), stream, cx));
                let _ = reply.send(Ok(id));
            }
        };
        let theme = cx.theme();
        let prefs = AppPrefs::global(cx).prefs().agents.clone();
        let rows = access_rows(&prefs);
        let list = v_flex().border_1().border_color(theme.border).rounded(theme.radius_lg).children(rows.into_iter().enumerate().map(
            |(i, (env, label, access))| {
                h_flex()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .when(i > 0, |r| r.border_t_1().border_color(theme.border))
                    .child(div().flex_1().child(environment_label(env, label, cx)))
                    .child(div().text_color(theme.muted_foreground).child(access.label()))
            },
        ));
        // Only its buttons close it: the agent waits for an answer.
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .keyboard(false)
            .overlay_closable(false)
            .title(title.clone())
            .child(
                v_flex()
                    .gap_3()
                    .text_sm()
                    .child(div().text_color(theme.muted_foreground).child(
                        "A program on this computer is asking to connect. Check that you started it: the name is what the program says it is, the path is where it really runs from.",
                    ))
                    .child(
                        v_flex()
                            .gap_0p5()
                            .px_3()
                            .py_2()
                            .rounded(theme.radius_lg)
                            .bg(theme.muted)
                            .child(div().font_weight(gpui_kit::FontWeight::MEDIUM).child(SharedString::from(name.clone())))
                            .child(div().font_family(theme.mono_font_family.clone()).text_xs().text_color(theme.muted_foreground).child(program.clone())),
                    )
                    .child(div().font_weight(gpui_kit::FontWeight::MEDIUM).child("If you allow it, it can run statements with this access:"))
                    .child(list)
                    .child(div().text_color(theme.muted_foreground).child(
                        "It never sees your passwords. It works in terminal tabs named after it and gives a reason for every statement, so you can follow along. You can change this later in Preferences › Agents.",
                    )),
            )
            .footer(
                DialogFooter::new()
                    .w_full()
                    .child(div().flex_1())
                    .child(Button::new("agent-deny").outline().label("Don’t allow").on_click(answer(false)))
                    .child(Button::new("agent-allow").primary().label(allow_label.clone()).on_click(answer(true))),
            )
    });
}

/// A value taken once, by whichever button is pressed first.
mod parking_lot_free {
    use std::sync::Mutex;

    pub struct Once<T>(Mutex<Option<T>>);

    impl<T> Once<T> {
        pub fn new(v: T) -> Self {
            Self(Mutex::new(Some(v)))
        }

        pub fn take(&self) -> Option<T> {
            self.0.lock().ok()?.take()
        }
    }
}

// ---------------------------------------------------------------------------
// The status bar's pill (mockup "The agent works in a terminal tab")
// ---------------------------------------------------------------------------

/// "Claude Code connected" with Disconnect, while an agent is connected.
/// Whether any agent is connected now (the rail's Agent icon and the
/// status bar's top line turn the accent colour).
pub fn any_connected(cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|h| !h.read(cx).connected().is_empty())
}

pub fn status_pill(cx: &App) -> Option<AnyElement> {
    let hub = Hub::try_global(cx)?;
    let names = hub.read(cx).connected();
    let first = names.first()?.clone();
    let theme = cx.theme();
    // A write waiting for the user's OK says so, and where (phase 10).
    let waiting = crate::agent_steps::AgentSteps::try_global(cx).and_then(|s| s.read(cx).waiting_ok()).map(|(id, agent, _)| {
        let conn = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        let agent = if agent.is_empty() { first.clone() } else { agent };
        format!("{agent} is waiting for your OK on {conn}")
    });
    let text: SharedString = match (&waiting, names.len()) {
        (Some(w), _) => w.clone().into(),
        (None, 1) => format!("{first} connected").into(),
        (None, n) => format!("{n} agents connected").into(),
    };
    let dot = if waiting.is_some() { theme.warning } else { theme.success };
    let all = names.clone();
    Some(
        h_flex()
            .id("agent-status")
            .px_2()
            .mx_1()
            .gap_1p5()
            .rounded(theme.radius)
            .bg(theme.selection)
            .text_xs()
            .text_color(theme.foreground)
            .child(div().size_1p5().rounded_full().bg(dot))
            .child(text.clone())
            .child(Button::new("agent-disconnect").outline().xsmall().label("Disconnect").on_click(move |_, _, cx| {
                let hub = Hub::global(cx);
                for name in &all {
                    hub.update(cx, |h, cx| h.disconnect(name, cx));
                }
            }))
            .into_any_element(),
    )
}

/// Disconnects every client of that name (Preferences › Agents).
pub fn disconnect(name: &str, cx: &mut App) {
    if let Some(hub) = Hub::try_global(cx) {
        hub.update(cx, |h, cx| h.disconnect(name, cx));
    }
}

/// Whether a client of that name is connected now.
pub fn is_connected(name: &str, cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|h| h.read(cx).is_connected(name))
}
