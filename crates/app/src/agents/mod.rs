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

pub mod access;
mod activity;
pub(crate) mod allow;
mod approval;
mod attention;
pub mod bridge;
mod check_tools;
pub(crate) mod asks;
mod catalog_tools;
pub mod code;
pub(crate) mod details;
mod collab_tools;
pub mod errors;
mod file_tools;
mod handles;
mod hold;
pub(crate) mod lock_wait;
pub mod identity;
mod names;
mod object_tools;
mod result_tools;
mod table_tools;
mod peer;
mod prompts;
mod record;
pub mod reconnect;
pub(crate) mod release;
mod resume;
mod requests;
pub mod sessions;
pub mod tools;
mod wait_tools;
pub(crate) mod wait_notify;

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::AllowedClient;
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
    /// The program on the other end (its session is bound to it, 14j).
    path: String,
    /// A handle on its socket, to disconnect it.
    stream: UnixStream,
}

/// A session's open tabs (14j): its terminals, and the files it opened
/// (phase 9b: the tabs carry its strip).
#[derive(Default)]
struct Live {
    terminals: Vec<WeakEntity<TerminalTab>>,
    files: Vec<WeakEntity<jnana_query::QueryTab>>,
    /// 14g: its short handles (t1, f1…).
    book: handles::HandleBook,
}

/// The agents connected now, and their sessions (14j): terminals, files
/// and requests are the session's, not the socket's.
#[derive(Default)]
pub struct Hub {
    clients: Vec<Client>,
    next: ClientId,
    /// Set while Jnana listens; setting it to true stops the listener.
    stop: Option<Arc<AtomicBool>>,
    sessions: sessions::Sessions,
    /// Each session's tabs open now, by token.
    live: std::collections::HashMap<String, Live>,
    /// Tool calls running now (14m counts them with the clients).
    running: usize,
    /// 14m: the macOS activity while agents work.
    activity: Option<activity::ActivityGuard<Box<dyn activity::Activity>>>,
    /// A resumed session's answer, for the client's next tool answer.
    resumed: std::collections::HashMap<ClientId, Value>,
    /// 14b: requests started with `async: true`, by session.
    requests: requests::Requests,
    /// The terminals an agent opened (by entity id), and which agent: a
    /// released or left terminal still says who opened it (live retest 5:
    /// Release rewrote opened_by to "the user").
    opened_by_agent: std::collections::HashMap<u64, String>,
    /// QA D-A2: merges that moved a session's hold (and its tabs) since its
    /// last answer, by session token: (merged-away id, kept id). The next
    /// answer to that session says so, whatever handle it used.
    merged_since: std::collections::HashMap<String, Vec<(uuid::Uuid, uuid::Uuid)>>,
    /// Run 10: the registered name of a session that ended, by its program
    /// and each connection it held (and `None`): its rows keep that name
    /// after it left, never the program's ("Claude Code connected").
    left_names: std::collections::HashMap<(String, Option<uuid::Uuid>), String>,
    /// Board AG: an agent has connected since Jnana started. From then the
    /// Agent icon and panel stay on every connection for the rest of the
    /// run (grey while none is connected).
    ever_connected: bool,
    /// The client saying goodbye now (its leave is clean, not a drop).
    ending: Option<ClientId>,
}

struct GlobalHub(Entity<Hub>);
impl Global for GlobalHub {}

impl Hub {
    pub fn global(cx: &App) -> Entity<Hub> {
        cx.global::<GlobalHub>().0.clone()
    }

    pub(crate) fn try_global(cx: &App) -> Option<Entity<Hub>> {
        cx.try_global::<GlobalHub>().map(|g| g.0.clone())
    }

    /// Phase 15c: the sessions' holds through the merged-into map.
    fn follow_merges(&mut self, cx: &mut Context<Self>) {
        let Some(profiles) = jnana_connections::ProfileStore::try_global(cx) else { return };
        let links = profiles.read(cx).links().clone();
        let moved = self.sessions.resolve_connections(|id| links.resolve(id));
        if !moved.is_empty() {
            for (token, was, now) in moved {
                self.merged_since.entry(token).or_default().push((was, now));
            }
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// QA D-A2: the merges `client`'s session hasn't been told of yet,
    /// taken (each is told once).
    pub(crate) fn take_merged_since(&mut self, client: ClientId) -> Vec<(uuid::Uuid, uuid::Uuid)> {
        let Some(token) = self.session_token(client) else { return Vec::new() };
        self.merged_since.remove(&token).unwrap_or_default()
    }

    /// The client's program name ("Claude Code"): how allowed clients,
    /// and Always allow know it.
    pub fn client_name(&self, id: ClientId) -> Option<String> {
        self.clients.iter().find(|c| c.id == id).map(|c| c.name.clone())
    }

    /// 17g: how the app names client `id` to the user: its session's
    /// registered name ("RaviBot"), else its program's name.
    pub fn agent_label(&self, id: ClientId) -> Option<String> {
        match self.sessions.of_client(id) {
            Some(s) => Some(s.label().to_string()),
            None => self.client_name(id),
        }
    }

    /// Phase 23: who an agent's stop names in Activity ("Stopped by
    /// LedgerBot"): its session's **registered** name only, never the
    /// program's. `None` before `register` (every tool is refused then).
    pub(crate) fn cancelled_by(&self, id: ClientId) -> Option<jnana_db::CancelledBy> {
        let name = self.sessions.of_client(id)?.identity.name.clone()?;
        Some(jnana_db::CancelledBy::Agent(name.into()))
    }

    /// 17g: client `id`'s session identity (name, purpose, folder,
    /// start), with its program name and path, for the agent's details.
    pub fn identity_of(&self, id: ClientId) -> Option<(identity::Identity, String, String)> {
        let s = self.sessions.of_client(id)?;
        Some((s.identity.clone(), s.name.clone(), s.path.clone()))
    }

    /// The names of the clients connected now, in the order they came.
    pub fn connected(&self) -> Vec<String> {
        self.clients.iter().map(|c| c.name.clone()).collect()
    }

    /// 17g: the clients connected now as the user knows them (their
    /// registered names), in the order they came.
    pub fn connected_labels(&self) -> Vec<String> {
        self.clients.iter().filter_map(|c| self.agent_label(c.id)).collect()
    }

    /// 17g: the user renames session `token` (AgentDetails' Rename…); the
    /// agent hears it once on its next answer. Why not, in the user's words.
    pub fn rename_session(&mut self, token: &str, name: &str, cx: &mut Context<Self>) -> Result<(), String> {
        identity::rename(&mut self.sessions, token, name, chrono::Utc::now())?;
        sessions::save(&self.sessions);
        cx.notify();
        Ok(())
    }

    pub fn is_connected(&self, name: &str) -> bool {
        self.clients.iter().any(|c| c.name == name)
    }

    /// The session token `id` is attached to (14j).
    pub fn session_token(&self, id: ClientId) -> Option<String> {
        self.sessions.of_client(id).map(|s| s.token.clone())
    }

    pub(crate) fn sessions(&self) -> &sessions::Sessions {
        &self.sessions
    }

    /// The client's name and program.
    pub(crate) fn client_of(&self, id: ClientId) -> Option<(String, String)> {
        self.clients.iter().find(|c| c.id == id).map(|c| (c.name.clone(), c.path.clone()))
    }

    fn live_of(&self, id: ClientId) -> Option<&Live> {
        self.live.get(&self.session_token(id)?)
    }

    /// The client's session's terminals still open, oldest first.
    pub fn terminals(&self, id: ClientId) -> Vec<Entity<TerminalTab>> {
        self.live_of(id).map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    /// Session `token`'s terminals still open (17i: its identity follows it).
    pub(crate) fn session_terminals(&self, token: &str) -> Vec<Entity<TerminalTab>> {
        self.live.get(token).map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    /// The client's session's files still open, oldest first.
    pub fn files(&self, id: ClientId) -> Vec<Entity<jnana_query::QueryTab>> {
        self.live_of(id).map(|l| l.files.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    /// 14g: tab `id`'s handle for client `client`, numbered now when it has
    /// none (a user's tab the agent is shown gets one too).
    pub(crate) fn handle(&mut self, client: ClientId, kind: handles::Kind, id: u64) -> Option<String> {
        let token = self.session_token(client)?;
        Some(self.live.entry(token).or_default().book.assign(kind, id))
    }

    /// The handle tab `id` has for client `client`, if any.
    pub(crate) fn handle_of(&self, client: ClientId, kind: handles::Kind, id: u64) -> Option<String> {
        self.live_of(client)?.book.get(kind, id)
    }

    /// The handle tab `id` has in session `token`, if any.
    pub(crate) fn handle_in(&self, token: &str, kind: handles::Kind, id: u64) -> Option<String> {
        self.live.get(token)?.book.get(kind, id)
    }

    /// The handle tab `id` of session `token` would have for client
    /// `client` once it resumes `token` (list_tabs' resumable): the
    /// handles the client has now stay, the resumed session's tabs number
    /// on after them, so no handle names two tabs (live retest 3).
    pub(crate) fn handle_after_resume(&self, client: ClientId, token: &str, kind: handles::Kind, id: u64) -> Option<String> {
        let old = &self.live.get(token)?.book;
        let mut book = self.live_of(client).map(|l| l.book.clone()).unwrap_or_default();
        book.absorb(old);
        book.get(kind, id)
    }

    /// The tab id handle `key` names for client `client`.
    pub(crate) fn resolve_handle(&self, client: ClientId, kind: handles::Kind, key: &str) -> Option<u64> {
        self.live_of(client)?.book.resolve(kind, key)
    }

    /// Whether terminal `tab` is one of session `token`'s open ones.
    pub(crate) fn session_has_terminal(&self, token: &str, tab: &Entity<TerminalTab>) -> bool {
        self.live.get(token).is_some_and(|l| l.terminals.iter().any(|t| t.entity_id() == tab.entity_id()))
    }

    pub(crate) fn add_file(&mut self, id: ClientId, tab: &Entity<jnana_query::QueryTab>, cx: &App) {
        let Some(token) = self.session_token(id) else { return };
        let live = self.live.entry(token.clone()).or_default();
        if !live.files.iter().any(|f| f.entity_id() == tab.entity_id()) {
            live.files.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::File, tab.entity_id().as_u64());
        if let Some(path) = tab.read(cx).file_path().map(std::path::Path::to_path_buf)
            && let Some(rec) = self.sessions.get_mut(&token)
            && !rec.files.contains(&path)
        {
            rec.files.push(path);
        }
        sessions::save(&self.sessions);
    }

    /// The agent's terminal: its session's, and it remembers the session
    /// (14j: `set_last_agent` records the token).
    pub(crate) fn add_terminal(&mut self, id: ClientId, tab: &Entity<TerminalTab>, cx: &mut Context<Self>) {
        let Some(token) = self.session_token(id) else { return };
        let name = self.client_name(id).unwrap_or_default();
        let live = self.live.entry(token.clone()).or_default();
        if !live.terminals.iter().any(|t| t.entity_id() == tab.entity_id()) {
            live.terminals.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::Terminal, tab.entity_id().as_u64());
        let terminal = tab.read(cx).id();
        if let Some(rec) = self.sessions.get_mut(&token)
            && !rec.terminals.contains(&terminal)
        {
            rec.terminals.push(terminal);
        }
        let connection = tab.read(cx).connection();
        let holds = self.holds(&token, connection);
        // Run 6: its registered name goes with it, so a restored or resumed
        // terminal says "Qa21Bot", not the program.
        let display = self.sessions.get(&token).and_then(|s| s.identity.name.clone());
        tab.update(cx, |t, cx| {
            t.set_agent_connected(true, cx);
            t.set_last_agent(Some(jnana_terminal::LastAgent { name, session: Some(token.clone()), display }), cx);
            t.set_agent_holds(holds, cx);
        });
        // 17i: the terminal draws the session's name (after this update).
        cx.defer(move |cx| details::push_identity(&token, cx));
        allow::sync_tab(tab, cx);
        sessions::save(&self.sessions);
        cx.notify();
    }

    /// Whether session `token` holds `connection` now (14i).
    fn holds(&self, token: &str, connection: uuid::Uuid) -> bool {
        self.sessions.get(token).is_some_and(|s| !s.expired(chrono::Utc::now()) && s.holds.iter().any(|(c, _)| *c == connection))
    }

    /// A client in: it resumes `session` when that is its own and free
    /// (14j), else it gets a new one. Its id, its token, and whether it
    /// resumed.
    fn add(&mut self, name: String, path: String, folder: Option<std::path::PathBuf>, stream: UnixStream, session: Option<String>, cx: &mut Context<Self>) -> (ClientId, String, bool) {
        self.next += 1;
        let id = self.next;
        let now = chrono::Utc::now();
        self.clients.push(Client { id, name: name.clone(), path: path.clone(), stream });
        self.ever_connected = true;
        let resumed = session.as_deref().is_some_and(|token| self.sessions.attach(token, &name, &path, id, now).is_ok());
        let token = if resumed { session.expect("resumed") } else { self.sessions.issue(&name, &path, id, now) };
        // 17g: the folder its program runs in, as read now from its process.
        if let Some(rec) = self.sessions.get_mut(&token) {
            rec.identity.folder = folder.or(rec.identity.folder.take());
        }
        sessions::save(&self.sessions);
        self.recount();
        cx.notify();
        (id, token, resumed)
    }

    /// `resume { session }` (14j): `id` takes `token` over; the session it
    /// had moves into it. Refused with `no_session` (14d).
    pub(crate) fn resume(&mut self, id: ClientId, token: &str) -> Result<(), AgentError> {
        let (name, path) = self.client_of(id).ok_or_else(errors::client_gone)?;
        let old = self.session_token(id).filter(|t| t != token);
        self.sessions.attach(token, &name, &path, id, chrono::Utc::now())?;
        if let Some(old) = old.as_deref() {
            self.requests.move_session(old, token);
        }
        if let Some(old) = old
            && let Some(moved) = self.live.remove(&old)
        {
            let live = self.live.entry(token.to_string()).or_default();
            live.terminals.extend(moved.terminals);
            live.files.extend(moved.files);
            // The handles the agent already has (this connection's) stay;
            // the resumed session's tabs number on after them. Live retest
            // 3: the other way round, the user's terminal went from t1 to t2
            // and t1 named the resumed terminal.
            let mut book = moved.book;
            book.absorb(&live.book);
            live.book = book;
        }
        sessions::save(&self.sessions);
        Ok(())
    }

    /// Re-tags a reopened terminal as session `token`'s (14j).
    pub(crate) fn adopt_terminal(&mut self, token: &str, tab: &Entity<TerminalTab>, terminal: uuid::Uuid) {
        let live = self.live.entry(token.to_string()).or_default();
        if !live.terminals.iter().any(|t| t.entity_id() == tab.entity_id()) {
            live.terminals.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::Terminal, tab.entity_id().as_u64());
        if let Some(rec) = self.sessions.get_mut(token)
            && !rec.terminals.contains(&terminal)
        {
            rec.terminals.push(terminal);
            sessions::save(&self.sessions);
        }
    }

    /// `release_file`: client `id` gives back `tab` (the user's again): it
    /// leaves the session's files, and its agent strip goes. Whether it was
    /// the client's.
    pub(crate) fn release_file(&mut self, id: ClientId, tab: &Entity<jnana_query::QueryTab>, cx: &mut Context<Self>) -> bool {
        let Some(token) = self.session_token(id) else { return false };
        let Some(live) = self.live.get_mut(&token) else { return false };
        let had = live.files.iter().any(|f| f.entity_id() == tab.entity_id());
        live.files.retain(|f| f.entity_id() != tab.entity_id());
        if let Some(path) = tab.read(cx).file_path().map(std::path::Path::to_path_buf)
            && let Some(rec) = self.sessions.get_mut(&token)
        {
            rec.files.retain(|p| *p != path);
        }
        sessions::save(&self.sessions);
        tab.update(cx, |f, cx| f.set_agent_strip(None, cx));
        cx.notify();
        had
    }

    /// Phase 23: the agent other than `id` working in a tab on `path` (or a
    /// file under it) now, by its name as the user knows it. `move_file`
    /// and `rename_file` refuse such a file, as they refuse the user's
    /// typing.
    pub(crate) fn file_held_by_other(&self, id: ClientId, path: &std::path::Path, cx: &App) -> Option<String> {
        let mine = self.session_token(id);
        self.live.iter().filter(|(token, _)| Some(*token) != mine.as_ref()).find_map(|(token, live)| {
            let holds = live.files.iter().filter_map(WeakEntity::upgrade).any(|f| f.read(cx).file_path().is_some_and(|p| p.starts_with(path)));
            holds.then(|| self.sessions.get(token).map(|s| s.label().to_string()).unwrap_or_else(|| "another agent".into()))
        })
    }

    /// Phase 23: a file moved or renamed: the sessions that keep it (to
    /// resume) keep its new path.
    pub(crate) fn file_moved(&mut self, from: &std::path::Path, to: &std::path::Path) {
        let mut changed = false;
        for rec in self.sessions.all_mut() {
            for p in rec.files.iter_mut() {
                if let Ok(rest) = p.strip_prefix(from) {
                    *p = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
                    changed = true;
                }
            }
        }
        if changed {
            sessions::save(&self.sessions);
        }
    }

    pub(crate) fn adopt_file(&mut self, token: &str, tab: &Entity<jnana_query::QueryTab>) {
        let live = self.live.entry(token.to_string()).or_default();
        if !live.files.iter().any(|f| f.entity_id() == tab.entity_id()) {
            live.files.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::File, tab.entity_id().as_u64());
    }

    // -----------------------------------------------------------------------
    // 14i: one agent per connection
    // -----------------------------------------------------------------------

    /// Whether `id`'s session may work on `connection` (`connection_busy`
    /// when another session holds it: always on, 17j).
    pub(crate) fn check_hold(&self, id: ClientId, connection: uuid::Uuid, cx: &App) -> Result<(), AgentError> {
        let Some(token) = self.session_token(id) else { return Err(errors::client_gone()) };
        let name = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        self.sessions.check_hold(&token, connection, &name, chrono::Utc::now())
    }

    /// `id`'s session holds `connection` from its first terminal or file
    /// there; its terminals there offer Release.
    pub(crate) fn hold(&mut self, id: ClientId, connection: uuid::Uuid, cx: &mut Context<Self>) {
        let Some(token) = self.session_token(id) else { return };
        if self.sessions.hold(&token, connection, chrono::Utc::now()) {
            self.set_holds(&token, connection, true, cx);
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// Who holds `connection`: the agent's name, since when, and whether
    /// it is `id`'s own session.
    pub(crate) fn holder(&self, id: Option<ClientId>, connection: uuid::Uuid) -> Option<(String, chrono::DateTime<chrono::Utc>, bool)> {
        let mine = id.and_then(|id| self.session_token(id));
        self.sessions.holder(connection, chrono::Utc::now()).map(|(s, since)| (s.label().to_string(), since, Some(&s.token) == mine.as_ref()))
    }

    /// When the holder of `connection` left and when its hold frees, if it
    /// is a session that left (in its grace).
    pub(crate) fn holder_left(&self, connection: uuid::Uuid) -> Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> {
        self.sessions.holder(connection, chrono::Utc::now()).and_then(|(s, _)| s.left())
    }

    /// Canvas agent-status: who holds `connection` and what — its session,
    /// since when, whether its client left, and its terminals and files
    /// open there (what becomes the user's on Release).
    pub(crate) fn hold_of(&self, connection: uuid::Uuid, cx: &App) -> Option<release::Hold> {
        let (s, since) = self.sessions.holder(connection, chrono::Utc::now())?;
        let live = self.live.get(&s.token);
        let terminals: Vec<Entity<TerminalTab>> =
            live.map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).filter(|t| t.read(cx).connection() == connection).collect()).unwrap_or_default();
        let files: Vec<Entity<jnana_query::QueryTab>> =
            live.map(|l| l.files.iter().filter_map(WeakEntity::upgrade).filter(|f| f.read(cx).connection(cx) == Some(connection)).collect()).unwrap_or_default();
        // B2 (Run 7): the session's registered name, as the user knows it.
        // QA Run 12 (defect 8): "left a transaction open" only while it is
        // away and that transaction is still open.
        let txn_open = terminals.iter().any(|t| t.read(cx).agent_own_txn().is_some() && t.read(cx).txn(cx).is_some());
        let left_txn = s.left().is_some() && s.left_txn.contains(&connection) && txn_open;
        Some(release::Hold { token: s.token.clone(), agent: s.label().to_string(), since, left: s.left(), left_txn, dropped: s.dropped(), terminals, files })
    }

    /// Release: session `token`'s files on `connection` leave it, as they
    /// are (their strips say it released them).
    pub(crate) fn release_files_of(&mut self, token: &str, connection: uuid::Uuid, cx: &mut Context<Self>) -> Vec<Entity<jnana_query::QueryTab>> {
        let Some(live) = self.live.get_mut(token) else { return Vec::new() };
        let files: Vec<Entity<jnana_query::QueryTab>> = live.files.iter().filter_map(WeakEntity::upgrade).filter(|f| f.read(cx).connection(cx) == Some(connection)).collect();
        live.files.retain(|w| !files.iter().any(|f| f.entity_id() == w.entity_id()));
        if let Some(rec) = self.sessions.get_mut(token) {
            let paths: Vec<std::path::PathBuf> = files.iter().filter_map(|f| f.read(cx).file_path().map(std::path::Path::to_path_buf)).collect();
            rec.files.retain(|p| !paths.contains(p));
        }
        sessions::save(&self.sessions);
        cx.notify();
        files
    }

    /// The strip's Release on session `token`'s terminals on `connection`.
    fn set_holds(&self, token: &str, connection: uuid::Uuid, holds: bool, cx: &mut Context<Self>) {
        let tabs: Vec<Entity<TerminalTab>> = self.live.get(token).map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default();
        for tab in tabs {
            if tab.read(cx).connection() == connection {
                tab.update(cx, |t, cx| t.set_agent_holds(holds, cx));
            }
        }
    }

    /// Release (the strip or the Agent page): no session holds
    /// `connection` any more.
    pub(crate) fn release_connection(&mut self, connection: uuid::Uuid, cx: &mut Context<Self>) {
        let tokens = self.sessions.release(connection, chrono::Utc::now());
        // 17b: a code run working there ends ("Ended: you released the connection").
        cx.defer(move |cx| code::connection_released(connection, cx));
        for token in &tokens {
            self.set_holds(token, connection, false, cx);
            record::forget_session(token, cx);
        }
        if !tokens.is_empty() {
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// Every hold ends (agents off).
    fn release_all(&mut self, cx: &mut Context<Self>) {
        let held = self.sessions.release_all();
        if held.is_empty() {
            return;
        }
        let tabs: Vec<Entity<TerminalTab>> = self.live.values().flat_map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade)).collect();
        for tab in tabs {
            tab.update(cx, |t, cx| t.set_agent_holds(false, cx));
        }
        sessions::save(&self.sessions);
        cx.notify();
    }

    /// A terminal or file on `connection` closed: a session with none of
    /// its tabs left there lets the connection go. `terminals` and `files`
    /// are the connection's tabs still open.
    pub(crate) fn recheck(
        &mut self,
        connection: uuid::Uuid,
        terminals: &[Entity<TerminalTab>],
        files: &[Entity<jnana_query::QueryTab>],
        cx: &mut Context<Self>,
    ) {
        // Each tab still open there, by the session it is (or was last) in.
        let mut left: Vec<String> = terminals.iter().filter_map(|t| self.session_of_terminal(t, cx)).collect();
        left.extend(files.iter().filter_map(|f| self.live.iter().find(|(_, l)| l.files.iter().any(|w| w.entity_id() == f.entity_id())).map(|(t, _)| t.clone())));
        let changed = self.sessions.release_unused(connection, chrono::Utc::now(), |token| left.iter().any(|t| t == token));
        if changed {
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// Release on a terminal's strip: it is the user's now, no longer the
    /// session's (it can be taken back only while the connection is free).
    pub(crate) fn forget_terminal(&mut self, tab: &Entity<TerminalTab>, cx: &App) {
        let terminal = tab.read(cx).id();
        for live in self.live.values_mut() {
            live.terminals.retain(|w| w.entity_id() != tab.entity_id());
        }
        for s in self.sessions.all_mut() {
            s.terminals.retain(|t| *t != terminal);
        }
        sessions::save(&self.sessions);
    }

    /// The session terminal `tab` is (or was last) the agent's in.
    pub(crate) fn session_of_terminal(&self, tab: &Entity<TerminalTab>, cx: &App) -> Option<String> {
        self.live_session_of(tab).or_else(|| tab.read(cx).last_agent().and_then(|a| a.session))
    }

    /// The session whose open terminals include `tab`.
    pub(crate) fn live_session_of(&self, tab: &Entity<TerminalTab>) -> Option<String> {
        self.live.iter().find(|(_, l)| l.terminals.iter().any(|w| w.entity_id() == tab.entity_id())).map(|(token, _)| token.clone())
    }

    /// The session whose files include the tab with entity `id`.
    pub(crate) fn live_session_of_file(&self, id: gpui_kit::EntityId) -> Option<String> {
        self.live.iter().find(|(_, l)| l.files.iter().any(|w| w.entity_id() == id)).map(|(token, _)| token.clone())
    }

    /// Every live session's terminals open on `connection`.
    pub(crate) fn all_terminals_on(&self, connection: uuid::Uuid, cx: &App) -> Vec<Entity<TerminalTab>> {
        self.live.values().flat_map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade)).filter(|t| t.read(cx).connection() == connection).collect()
    }

    /// Session `token`'s terminals open on `connection`.
    pub(crate) fn session_terminals_on(&self, id: ClientId, connection: uuid::Uuid, cx: &App) -> Vec<Entity<TerminalTab>> {
        self.terminals(id).into_iter().filter(|t| t.read(cx).connection() == connection).collect()
    }

    /// Terminal `id` was opened by agent `name` (open_terminal).
    pub(crate) fn note_opened(&mut self, id: u64, name: &str) {
        self.opened_by_agent.insert(id, name.to_string());
    }

    /// The agent that opened terminal `id`, if one did.
    pub(crate) fn opened_by(&self, id: u64) -> Option<&str> {
        self.opened_by_agent.get(&id).map(String::as_str)
    }

    /// The connected agents working on `connection` now: the one holding
    /// it, and any with a terminal or file there (by client name, once).
    pub(crate) fn agents_on(&self, connection: uuid::Uuid, cx: &App) -> Vec<String> {
        let mut names = Vec::new();
        for c in &self.clients {
            let holds = self.holder(Some(c.id), connection).is_some_and(|(_, _, mine)| mine);
            let works = !self.session_terminals_on(c.id, connection, cx).is_empty()
                || self.files(c.id).iter().any(|f| f.read(cx).connection(cx) == Some(connection));
            if (holds || works) && !names.contains(&c.name) {
                names.push(c.name.clone());
            }
        }
        names
    }

    /// The answer a resumed session gives on its client's next tool call.
    pub(crate) fn set_resumed(&mut self, id: ClientId, answer: Value) {
        self.resumed.insert(id, answer);
    }

    fn take_resumed(&mut self, id: ClientId) -> Option<Value> {
        self.resumed.remove(&id)
    }

    /// 14m: the activity follows the clients and the calls running.
    fn recount(&mut self) {
        let count = self.clients.len() + self.running;
        if count == 0 && self.activity.is_none() {
            return;
        }
        self.activity.get_or_insert_with(|| activity::ActivityGuard::new(activity::system())).follow(count);
    }

    fn call_started(&mut self) {
        self.running += 1;
        self.recount();
    }

    fn call_ended(&mut self, id: ClientId) {
        self.running = self.running.saturating_sub(1);
        self.sessions.seen(id, chrono::Utc::now());
        self.recount();
    }

    /// The client left (or was disconnected): its session waits for the
    /// grace (decision 8); its terminals stay open for the user to read,
    /// and say it is gone.
    fn remove(&mut self, id: ClientId, cx: &mut Context<Self>) {
        let Some(at) = self.clients.iter().position(|c| c.id == id) else { return };
        let client = self.clients.remove(at);
        let _ = client.stream.shutdown(std::net::Shutdown::Both);
        self.client_left(id, &client.name, cx);
    }

    /// Client `id` (agent `name`) is gone, its socket closed: what its
    /// leaving does to its tabs, the log and its session.
    fn client_left(&mut self, id: ClientId, name: &str, cx: &mut Context<Self>) {
        // Run 12d: the log and the panel say its registered name ("Qa32Bot
        // left"), never its program's (still attached here: detached below).
        let shown = self.sessions.of_client(id).map(|s| s.label().to_string()).unwrap_or_else(|| name.to_string());
        if let Some(live) = self.live_of(id) {
            let (terminals, files): (Vec<_>, Vec<_>) =
                (live.terminals.iter().filter_map(WeakEntity::upgrade).collect(), live.files.iter().filter_map(WeakEntity::upgrade).collect());
            for tab in terminals {
                // Its write waiting for Run it is cancelled: never run for
                // an agent that left (it hears so when it resumes).
                approval::cancel_approvals(&tab, "the agent disconnected", cx);
                tab.update(cx, |t, cx| {
                    t.set_agent_connected(false, cx);
                    // QA Run 12 (defect 7): a terminal it left never says
                    // it is working in it ("reconnected this terminal …
                    // and is working in it"): its usual "not connected"
                    // copy instead.
                    t.set_strip_note(None, cx);
                });
            }
            for file in files {
                file.update(cx, |f, cx| f.set_agent_strip(None, cx));
            }
        }
        // "Claude Code left (its session ended)" where it was working,
        // unless another client of that name still is.
        if !self.clients.iter().any(|c| c.name == name) {
            // QA Run 11b: a drop can resume until its grace ends; a clean
            // leave (goodbye) cannot.
            let until = (self.ending != Some(id)).then(|| chrono::Local::now() + chrono::Duration::from_std(sessions::GRACE).expect("grace"));
            crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.left(name, &shown, until, cx));
        }
        self.resumed.remove(&id);
        // The answers kept for its uncollected requests go with it.
        if let Some(token) = self.session_token(id) {
            record::forget_session(&token, cx);
        }
        self.sessions.detach(id, chrono::Utc::now());
        sessions::save(&self.sessions);
        self.recount();
        // 17b (decision 11): its code run stops at once.
        cx.defer(move |cx| code::client_left(id, cx));
        cx.notify();
    }

    /// Run 9: the agent closed its MCP connection (its bridge said
    /// goodbye): its session ends now, not after the grace. Its name is
    /// free again and its connections are no longer held; its terminals
    /// stay the user's. The tokens that ended.
    fn end(&mut self, id: ClientId, cx: &mut Context<Self>) -> Vec<String> {
        let token = self.session_token(id);
        // QA Run 11b: a terminal with its own transaction open stays held
        // (the panel and pill say so); every other terminal is the user's.
        let mut txn: Vec<uuid::Uuid> = Vec::new();
        let mut freed: Vec<Entity<TerminalTab>> = Vec::new();
        if let Some(live) = token.as_deref().and_then(|t| self.live.get(t)) {
            for tab in live.terminals.iter().filter_map(WeakEntity::upgrade) {
                let t = tab.read(cx);
                if t.agent_own_txn().is_some() {
                    if !txn.contains(&t.connection()) {
                        txn.push(t.connection());
                    }
                } else {
                    freed.push(tab.clone());
                }
            }
        }
        self.ending = Some(id);
        self.remove(id, cx);
        self.ending = None;
        if let Some(s) = token.as_deref().and_then(|t| self.sessions.get_mut(t)) {
            s.end_clean(chrono::Utc::now(), txn.clone());
        }
        if !txn.is_empty() {
            let freed: Vec<Entity<TerminalTab>> = freed.into_iter().filter(|t| !txn.contains(&t.read(cx).connection())).collect();
            for tab in freed {
                tab.update(cx, |t, cx| t.set_agent_holds(false, cx));
            }
            sessions::save(&self.sessions);
        }
        self.expire(cx)
    }

    /// Sessions past the grace go: their terminals stay the user's, and
    /// no longer offer Release (14i).
    /// The tokens that expired.
    fn expire(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        let gone = self.sessions.expire(chrono::Utc::now());
        if gone.is_empty() {
            return Vec::new();
        }
        for s in &gone {
            if let Some(name) = &s.identity.name {
                for (c, _) in &s.holds {
                    self.left_names.insert((s.name.clone(), Some(*c)), name.clone());
                }
                self.left_names.insert((s.name.clone(), None), name.clone());
            }
            self.requests.drop_session(&s.token);
            record::forget_session(&s.token, cx);
            if let Some(live) = self.live.remove(&s.token) {
                for tab in live.terminals.iter().filter_map(WeakEntity::upgrade) {
                    tab.update(cx, |t, cx| t.set_agent_holds(false, cx));
                }
            }
            log::info!("agents: session of {} expired", s.name);
        }
        sessions::save(&self.sessions);
        cx.notify();
        gone.into_iter().map(|s| s.token).collect()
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

type HelloReply = std::sync::mpsc::Sender<Result<Welcome, AgentError>>;

/// The hello's answer (14j): the session, for the bridge to keep and send
/// again when it reconnects.
fn welcome_line(w: &Welcome) -> Value {
    json!({ "ok": true, "result": { "connected": true, "session": w.session, "resumed": w.resumed } })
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
    // 14j: the sessions kept across a restart, waiting for their agents.
    let hub = cx.new(|_| Hub { sessions: sessions::load(), ..Hub::default() });
    cx.set_global(GlobalHub(hub.clone()));
    // 17b: runs a quit left open end as stopped by Jnana; old records go.
    code::start(cx);
    // 17g: AgentDetails wherever an agent's name shows.
    details::start(cx);
    // Phase 15c (decision 10): holds kept on a merged-away connection move to
    // the kept one, at launch and after each merge.
    // The merge planner asks who holds what (decision 2: two agents holding
    // the two copies wait). Read from the hub, never the profile store,
    // which is mid-update when it asks.
    cx.set_global(jnana_connections::OpenStateHook(std::rc::Rc::new(|cx: &App, open: &mut jnana_connections::merge::OpenState| {
        let Some(hub) = Hub::try_global(cx) else { return };
        for s in hub.read(cx).sessions.all() {
            for (connection, _) in &s.holds {
                open.held_by.insert(*connection, s.label().to_string());
            }
        }
        // An agent's run waiting for the user's answer there (an approval
        // card, Run anyway, a file's dialog): the merge waits.
        for id in prompts::waiting_connections(cx) {
            if !open.agent_request.contains(&id) {
                open.agent_request.push(id);
            }
        }
    })));
    follow_profile_merges(&hub, cx);
    started_at();
    // An access change (connection dialog, Preferences) is told to the
    // agents working there.
    allow::watch_access(cx);
    let (target_window, target_startup) = (window, startup.clone());
    cx.set_global(StartupRef(startup.clone()));
    let (tx, mut rx) = mpsc::unbounded::<Job>();

    let follow = {
        let hub = hub.clone();
        move |cx: &mut App| {
            let enabled = AppPrefs::global(cx).prefs().agents.enabled;
            let listening = hub.read(cx).stop.is_some();
            // 14i: agents off: no holds (one agent per connection is always on, 17j).
            if !enabled && hub.read(cx).sessions.all().iter().any(|s| !s.holds.is_empty()) {
                hub.update(cx, |h, cx| h.release_all(cx));
            }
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
    // 14a: how each transaction ended, for wait_transaction.
    {
        let t = target.clone();
        let registry = jnana_connections::ConnectionRegistry::global(cx);
        cx.subscribe(&registry, move |_, event: &jnana_connections::RegistryEvent, cx| wait_tools::on_registry(event, &t, cx)).detach();
    }
    cx.spawn(async move |cx| {
        while let Some(job) = rx.next().await {
            match job {
                Job::Hello { name, path, session, peer, stream, reply } => {
                    let target = target.clone();
                    _ = cx.update(|cx| hello(name, path, session, peer, stream, reply, &target, cx));
                }
                Job::Call { client, id, tool, args, reply } => {
                    let target = target.clone();
                    cx.spawn(async move |cx| {
                        let known = cx.update(|cx| Hub::try_global(cx).is_some_and(|h| h.read(cx).client_name(client).is_some()));
                        // 17g: every tool but register (and resume) waits
                        // for a name; nothing runs before it.
                        let unnamed = known
                            && !identity::BEFORE_NAME.contains(&tool.as_str())
                            && !catalog_tools::RESOURCE_CALLS.contains(&tool.as_str())
                            && !cx.update(|cx| {
                                Hub::try_global(cx).is_some_and(|h| {
                                    let h = h.read(cx);
                                    h.session_token(client).is_some_and(|t| identity::has_name(&h.sessions, &t))
                                })
                            });
                        let mut result = if unnamed {
                            Err(identity::needs_name())
                        } else if known {
                            log::info!("agents: client {client} {tool}");
                            // 14m: a call running keeps the activity.
                            cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.call_started()));
                            let result = tools::run(client, &tool, &args, &target, cx).await;
                            cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.call_ended(client)));
                            result
                        } else {
                            Err(errors::client_gone())
                        };
                        // 14j: the first answer after the bridge resumed its
                        // session says what came back.
                        if let Ok(Value::Object(out)) = &mut result
                            && let Some(resumed) = cx.update(|cx| Hub::try_global(cx).and_then(|h| h.update(cx, |h, _| h.take_resumed(client))))
                        {
                            out.insert("resumed".into(), resumed);
                        }
                        // 17g: a rename by the user is told once, on this
                        // answer or refusal.
                        let renamed = cx.update(|cx| {
                            Hub::try_global(cx).and_then(|h| {
                                h.update(cx, |h, _| {
                                    let token = h.session_token(client)?;
                                    let told = identity::take_renamed(&mut h.sessions, &token);
                                    if told.is_some() {
                                        sessions::save(&h.sessions);
                                    }
                                    told
                                })
                            })
                        });
                        if let Some(renamed) = renamed {
                            match &mut result {
                                Ok(Value::Object(out)) => {
                                    out.insert("renamed".into(), renamed);
                                }
                                Ok(_) => {}
                                Err(e) => {
                                    let mut extra = e.extra.take().unwrap_or_else(|| serde_json::json!({}));
                                    extra["renamed"] = renamed;
                                    e.extra = Some(extra);
                                }
                            }
                        }
                        // A transaction of this session that Jnana rolled
                        // back by itself since the last answer is said on
                        // this one (never silent), taken once.
                        if let Ok(Value::Object(out)) = &mut result {
                            let lost = cx.update(|cx| {
                                let token = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client));
                                token.map(|tk| wait_tools::take_lost(&tk, cx)).unwrap_or_default()
                            });
                            if !lost.is_empty() {
                                out.insert("transaction_lost".into(), Value::Array(lost));
                            }
                            // The user's Always allow choices since its last
                            // answer: what now runs without asking, or asks again.
                            let changed = cx.update(|cx| {
                                let name = Hub::try_global(cx).and_then(|h| h.read(cx).client_name(client));
                                name.map(|n| allow::take_notices(&n, cx)).unwrap_or_default()
                            });
                            if !changed.is_empty() {
                                out.insert("always_allow_changed".into(), Value::Array(changed));
                            }
                            // The user changed its access on a connection it
                            // works on (connection dialog, Preferences).
                            let access = cx.update(|cx| {
                                let name = Hub::try_global(cx).and_then(|h| h.read(cx).client_name(client));
                                name.map(|n| allow::take_access_notices(&n, cx)).unwrap_or_default()
                            });
                            if !access.is_empty() {
                                out.insert("access_changed".into(), Value::Array(access));
                            }
                        }
                        // Canvas agent-status: the user released a
                        // connection from this session since its last
                        // answer. Told once, on an answer or a refusal.
                        let released = cx.update(|cx| {
                            let token = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client));
                            token.map(|tk| release::take(&tk, cx)).unwrap_or_default()
                        });
                        if !released.is_empty() {
                            match &mut result {
                                Ok(Value::Object(out)) => {
                                    out.insert("released".into(), Value::Array(released));
                                }
                                Ok(_) => {}
                                Err(e) => {
                                    let mut extra = e.extra.take().unwrap_or_else(|| serde_json::json!({}));
                                    extra["released"] = Value::Array(released);
                                    e.extra = Some(extra);
                                }
                            }
                        }
                        let _ = reply.send(reply_line(&id, result));
                    })
                    .detach();
                }
                Job::Bye { client, ended } => {
                    let target = target.clone();
                    _ = cx.update(|cx| {
                        if let Some(hub) = Hub::try_global(cx) {
                            let gone = hub.update(cx, |h, cx| if ended { h.end(client, cx) } else { h.remove(client, cx); Vec::new() });
                            if !gone.is_empty() {
                                resume::let_go(&gone, &target, cx);
                            }
                        }
                    });
                }
            }
        }
    })
    .detach();

    // 14j: sessions past the grace go; their terminals stay the user's.
    {
        let hub = hub.clone();
        let window = target_window;
        let startup = target_startup;
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                let gone = cx.update(|cx| hub.update(cx, |h, cx| h.expire(cx)));
                if !gone.is_empty() {
                    _ = cx.update(|cx| resume::let_go(&gone, &Target { window, startup: startup.clone() }, cx));
                }
            }
        })
        .detach();
    }

    cx.on_app_quit(|cx| {
        unbind();
        // 17b (decision 13): live code runs end stopped by Jnana.
        code::quit(cx);
        async {}
    })
    .detach();
}

pub use resume::retag;
pub(crate) use approval::cancel_approvals;

/// The user released `connection` (the strip's Release or the Agent
/// page's, 14i): no agent holds it, and the holder's terminals there are
/// the user's.
pub fn release(connection: uuid::Uuid, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| h.release_connection(connection, cx));
}

/// Canvas agent-status: who holds `connection` and what (the hold line).
pub(crate) fn hold_of(connection: uuid::Uuid, cx: &App) -> Option<release::Hold> {
    Hub::try_global(cx)?.read(cx).hold_of(connection, cx)
}

/// Release: the holder's files on `connection` leave its session.
pub(crate) fn release_files_of(token: &str, connection: uuid::Uuid, cx: &mut App) -> Vec<Entity<jnana_query::QueryTab>> {
    let Some(hub) = Hub::try_global(cx) else { return Vec::new() };
    hub.update(cx, |h, cx| h.release_files_of(token, connection, cx))
}

/// Phase 15c (decision 10): holds kept on a merged-away connection move to
/// the kept one, now and after each merge.
fn follow_profile_merges(hub: &Entity<Hub>, cx: &mut App) {
    let Some(profiles) = jnana_connections::ProfileStore::try_global(cx) else { return };
    hub.update(cx, |h, cx| h.follow_merges(cx));
    cx.subscribe(&profiles, |_, event: &jnana_connections::ProfileEvent, cx| {
        if matches!(event, jnana_connections::ProfileEvent::Merged { .. } | jnana_connections::ProfileEvent::PassDone)
            && let Some(hub) = Hub::try_global(cx)
        {
            hub.update(cx, |h, cx| h.follow_merges(cx));
        }
    })
    .detach();
}

/// For the headless tests (QA D-A): an agent session `name` holding
/// `connection`, with the hub (made as `start` makes it, without the
/// socket) following merges.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn hold_for_test(name: &str, connection: uuid::Uuid, cx: &mut App) {
    let hub = match Hub::try_global(cx) {
        Some(hub) => hub,
        None => {
            let hub = cx.new(|_| Hub::default());
            cx.set_global(GlobalHub(hub.clone()));
            follow_profile_merges(&hub, cx);
            hub
        }
    };
    hub.update(cx, |h, _| {
        let now = chrono::Utc::now();
        let token = h.sessions.issue(name, "/test", TEST_CLIENT, now);
        h.sessions.hold(&token, connection, now);
    });
}

/// The schema a table name alone means on a connection with no session
/// (Postgres `public`, Oracle the user, MariaDB the database).
pub(crate) fn default_schema(p: &jnana_db::ConnectionProfile) -> String {
    file_tools::default_schema(p)
}

/// The name of the session `token` whose own terminal `terminal` is (it
/// opened it), while Jnana still knows the session: a restored terminal
/// keeps "RaviBot · Terminal" until the agent takes it back (QA pass 2).
pub(crate) fn owner_name(token: &str, terminal: uuid::Uuid, cx: &App) -> Option<String> {
    let hub = Hub::try_global(cx)?;
    let rec = hub.read(cx).sessions.get(token)?;
    rec.terminals.contains(&terminal).then(|| rec.label().to_string())
}

/// The registered name of the session whose terminal `terminal` is (one
/// it holds now first), for its title.
pub(crate) fn terminal_owner(terminal: uuid::Uuid, cx: &App) -> Option<String> {
    let hub = Hub::try_global(cx)?;
    let h = hub.read(cx);
    let all = h.sessions.all();
    let mine: Vec<_> = all.iter().filter(|s| s.terminals.contains(&terminal) && s.identity.name.is_some()).collect();
    mine.iter().find(|s| s.held_by.is_some()).or(mine.first()).map(|s| s.label().to_string())
}

/// 17g (QA): how the user knows the agent whose program is `program` (the
/// key rows and logs keep) on `connection`: the registered name of the
/// session that holds it (attached first), else of the only attached
/// session of that program; else the program's name.
pub fn shown_name(connection: Option<uuid::Uuid>, program: &str, cx: &App) -> String {
    let Some(hub) = Hub::try_global(cx) else { return program.to_string() };
    let h = hub.read(cx);
    let named: Vec<&sessions::SessionRec> = h.sessions.all().iter().filter(|s| s.name == program && s.identity.name.is_some()).collect();
    let holds = |s: &&sessions::SessionRec| connection.is_some_and(|c| s.holds.iter().any(|(h, _)| *h == c));
    // A connected session before one that only still holds the connection
    // since it left (QA round 2: the pill said RaviBot, gone, while QaBot
    // worked).
    let attached: Vec<_> = named.iter().filter(|s| s.held_by.is_some()).collect();
    let pick = named
        .iter()
        .find(|s| holds(s) && s.held_by.is_some())
        .or_else(|| (attached.len() == 1).then(|| attached[0]))
        .or_else(|| named.iter().find(|s| holds(s)));
    // Run 10: a session that ended keeps its name on what it did there.
    let left = || h.left_names.get(&(program.to_string(), connection)).or_else(|| h.left_names.get(&(program.to_string(), None))).cloned();
    pick.map(|s| s.label().to_string()).or_else(left).unwrap_or_else(|| program.to_string())
}

/// B2 (Run 7): the one name the user knows client `client` by in what Jnana
/// shows (the status bar, Activity, the lock-wait sidebar, the Commit bar's
/// waiter): its session's registered name; else the terminal's agent as
/// [`shown_name`] says it; never "The agent".
pub(crate) fn name_of_agent(client: ClientId, tab: &Entity<TerminalTab>, cx: &App) -> String {
    let t = tab.read(cx);
    Hub::try_global(cx)
        .and_then(|h| h.read(cx).agent_label(client))
        .or_else(|| t.agent_name().map(|p| shown_name(Some(t.connection()), p, cx)))
        .unwrap_or_else(|| "An agent".to_string())
}

/// B2 (Run 7): client `client` works in terminal `tab` as a guest under
/// `program` (the key): the terminal shows its registered name on its
/// blocks, card and lines.
pub(crate) fn name_guest(client: ClientId, tab: &Entity<TerminalTab>, program: &str, cx: &mut App) {
    let name = Hub::try_global(cx).and_then(|h| h.read(cx).agent_label(client));
    tab.update(cx, |t, cx| t.set_guest_name(program, name, cx));
}

/// The client id [`hold_for_test`]'s session is held by.
const TEST_CLIENT: ClientId = 9_000;

/// For the headless tests (QA round 2): terminal `tab` becomes the own
/// terminal of [`hold_for_test`]'s agent, as `open_terminal` makes it (its
/// session's, with the agent's name on it).
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn give_terminal_for_test(tab: &Entity<TerminalTab>, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let Some((name, token)) = hub.read(cx).sessions.of_client(TEST_CLIENT).map(|s| (s.name.clone(), s.token.clone())) else { return };
    let agent = jnana_db::AgentSession { name: name.as_str().into(), read_only: false, ask_writes: false };
    tab.update(cx, |t, cx| t.set_agent(agent, cx));
    hub.update(cx, |h, cx| h.add_terminal(TEST_CLIENT, tab, cx));
    tab.update(cx, |t, cx| t.set_last_agent(Some(jnana_terminal::LastAgent { name, session: Some(token), display: None }), cx));
}

/// For the headless tests (QA round 2): [`hold_for_test`]'s agent's client
/// goes, as when its socket closes: what Jnana does then (its terminals
/// say it left, the log says "left", the session waits for the grace).
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn leave_for_test(cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| {
        let name = h.sessions.of_client(TEST_CLIENT).map(|s| s.name.clone()).unwrap_or_default();
        h.client_left(TEST_CLIENT, &name, cx);
    });
}

/// For the headless tests (QA Run 11b): [`hold_for_test`]'s agent says
/// goodbye (a clean leave): its session ends at once unless a terminal of
/// its own has its transaction open.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn goodbye_for_test(cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| {
        let Some((token, name)) = h.sessions.of_client(TEST_CLIENT).map(|s| (s.token.clone(), s.name.clone())) else { return };
        let txn: Vec<uuid::Uuid> = h
            .live
            .get(&token)
            .map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).filter(|t| t.read(cx).agent_own_txn().is_some()).map(|t| t.read(cx).connection()).collect())
            .unwrap_or_default();
        h.ending = Some(TEST_CLIENT);
        h.client_left(TEST_CLIENT, &name, cx);
        h.ending = None;
        if let Some(s) = h.sessions.get_mut(&token) {
            s.end_clean(chrono::Utc::now(), txn);
        }
        let gone = h.expire(cx);
        drop(gone);
    });
}

/// For the headless tests (Run 12d): [`hold_for_test`]'s agent registers
/// `name` (17g), as `register` does.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn register_name_for_test(name: &str, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, _| {
        let Some(token) = h.sessions.of_client(TEST_CLIENT).map(|s| s.token.clone()) else { return };
        if let Some(s) = h.sessions.get_mut(&token) {
            s.identity.name = Some(name.to_string());
        }
    });
}

/// For the headless tests (the stuck-terminal fix): what a call that runs
/// `sql` in `tab` answers at once on a lost or connecting terminal.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn not_connected_for_test(tab: &Entity<TerminalTab>, sql: &str, cx: &App) -> Option<Value> {
    tools::not_connected_answer(tab, sql, cx)
}

/// For the headless tests (QA round 2, item 5): Jnana commits by itself
/// after step `step` of the agent in its terminal `tab` (Always allow
/// commits), answering `answer` (JSON text): Jnana's line on the agent's
/// thread.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn note_commit_for_test(tab: &Entity<TerminalTab>, step: Option<u32>, answer: &str, cx: &mut App) {
    let connection = tab.read(cx).connection();
    let agent = tab.read(cx).agent_name().unwrap_or("Agent").to_string();
    let answer: Value = serde_json::from_str(answer).unwrap_or(Value::Null);
    tools::note_jnana_commit(tab, connection, &agent, step, &answer, cx);
}

/// For the headless tests (QA D-A2): the answer [`hold_for_test`]'s agent
/// gets next for a call that ran to `result` with no connection argument
/// (a terminal handle), as [`tools::run`] marks it.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn next_answer_for_test(result: Result<Value, AgentError>, cx: &mut App) -> Result<Value, AgentError> {
    let since = Hub::try_global(cx).map(|h| h.update(cx, |h, _| h.take_merged_since(TEST_CLIENT))).unwrap_or_default();
    tools::merged_since_note(result, &since, cx)
}

/// For the headless tests (QA D-A): the answer a tool call with `args`
/// gives when it ran to `result`, as [`tools::run`] marks it for a
/// merged-away connection id.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn answer_for_test(args: &Value, result: Result<Value, AgentError>, cx: &App) -> Result<Value, AgentError> {
    match tools::merged_connection_arg(args, cx) {
        Some((was, now, name)) => tools::mark_merged(result, was, now, &name),
        None => result,
    }
}

/// For the headless tests (canvas terminal-offline): `agent`'s reconnect
/// of `connection` with `why`, answered as the tool answers it.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub async fn reconnect_connection_for_test(agent: &str, connection: uuid::Uuid, why: &str, cx: &mut gpui_kit::AsyncApp) -> Result<Value, AgentError> {
    let name = cx.update(|cx| {
        jnana_connections::ProfileStore::global(cx).read(cx).profile(connection).map(tools::agent_name).unwrap_or_default()
    });
    let outcome = reconnect::reconnect_connection_now(agent, connection, why, cx).await;
    reconnect::answer(&outcome, &name)
}

/// 17g: `register({name, purpose?})` for `client`'s session.
pub(crate) fn register_call(client: ClientId, args: &Value, cx: &mut App) -> Result<Value, AgentError> {
    let (out, token) = Hub::global(cx).update(cx, |h, cx| {
        let token = h.session_token(client).ok_or_else(errors::client_gone)?;
        let out = identity::register(&mut h.sessions, &token, args, chrono::Utc::now())?;
        sessions::save(&h.sessions);
        cx.notify();
        Ok::<_, AgentError>((out, token))
    })?;
    // 17i: its terminals show the name from now on.
    details::push_identity(&token, cx);
    Ok(out)
}

/// 17g: the user renames the agent session `token` (AgentDetails'
/// Rename…). Why not, in the user's words.
pub fn rename_agent(token: &str, name: &str, cx: &mut App) -> Result<(), String> {
    let Some(hub) = Hub::try_global(cx) else { return Err("Agents are off".into()) };
    hub.update(cx, |h, cx| h.rename_session(token, name, cx))?;
    details::push_identity(token, cx);
    // QA pass 2: the session's code runs say the new name from now on (their
    // header, strips, notes); rows already made keep theirs (decision 33).
    let shown = hub.read(cx).sessions.get(token).map(|s| s.label().to_string());
    if let (Some(runs), Some(shown)) = (code::run::CodeRuns::try_global(cx), shown.as_ref()) {
        runs.update(cx, |r, cx| {
            for run in r.runs.iter_mut().filter(|run| run.session == token) {
                run.agent = shown.clone();
            }
            cx.notify();
        });
    }
    // Every tab of this session that carries its strip says the new name.
    if let Some(shown) = shown {
        let files: Vec<Entity<jnana_query::QueryTab>> =
            hub.read(cx).live.get(token).map(|l| l.files.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default();
        for f in files {
            f.update(cx, |f, cx| f.rename_agent_strip(&shown, cx));
        }
    }
    // QA pass 3: every terminal of the session takes the new name, the
    // restored and adopted ones too (push_identity reaches only the live
    // ones); answers then name them so. Old Activity rows keep theirs
    // (decision 33).
    if let Some(shown) = hub.read(cx).sessions.get(token).map(|s| s.label().to_string()) {
        for tab in session_terminals_anywhere(token, cx) {
            tab.update(cx, |t, cx| {
                let title = resume::agent_title(&shown, &t.title());
                t.set_title(title.into(), cx);
            });
        }
    }
    cx.refresh_windows();
    Ok(())
}

/// The window's workspace, for what the hub has no handle to.
struct StartupRef(Entity<Startup>);
impl gpui_kit::Global for StartupRef {}

/// Every open terminal of session `token`: the ones it holds, the ones it
/// opened or adopted, and restored ones that remember it.
fn session_terminals_anywhere(token: &str, cx: &App) -> Vec<Entity<TerminalTab>> {
    let Some(hub) = Hub::try_global(cx) else { return Vec::new() };
    let h = hub.read(cx);
    let ids: Vec<uuid::Uuid> = h.sessions.get(token).map(|s| s.terminals.clone()).unwrap_or_default();
    let mut tabs = h.session_terminals(token);
    let Some(ws) = cx.try_global::<StartupRef>().and_then(|s| s.0.read(cx).workspace()) else { return tabs };
    for tab in ws.read(cx).terminal_tabs() {
        let t = tab.read(cx);
        let mine = ids.contains(&t.id()) || t.last_agent().is_some_and(|a| a.session.as_deref() == Some(token));
        if mine && !tabs.contains(&tab) {
            tabs.push(tab);
        }
    }
    tabs
}

/// Who holds `connection` now (the Agent page): the agent and since when.
pub fn holder(connection: uuid::Uuid, cx: &App) -> Option<(String, chrono::DateTime<chrono::Utc>)> {
    Hub::try_global(cx)?.read(cx).holder(None, connection).map(|(name, since, _)| (name, since))
}

/// 14i: may `client` work on `connection`? A refusal (`connection_busy`)
/// leaves the refused agent's line in that connection's log (canvas agent
/// activity, Spec (d)): "Codex was refused · Claude Code holds Local
/// Postgres since 16:52, so nothing Codex asked ran here · Not run:
/// connection busy", with the refusal it got.
pub(crate) fn check_hold(client: ClientId, connection: uuid::Uuid, cx: &mut App) -> Result<(), AgentError> {
    let hub = Hub::global(cx);
    let refused = hub.read(cx).check_hold(client, connection, cx);
    if let Err(e) = &refused {
        let who = hub.read(cx).agent_label(client).unwrap_or_default();
        let holder = hub.read(cx).holder(Some(client), connection);
        let conn = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        if let Some((by, since, _)) = holder {
            let left = hub.read(cx).holder_left(connection);
            // Its own line, by the refused agent (never the holder's), with
            // what it was told: nothing it asked ran here.
            let sentence = busy_line(&who, &by, &conn, since, left);
            let entry = crate::agent_steps::Entry {
                by: jnana_terminal::RunBy::Agent,
                actor: Some(who.clone()),
                title: "Was refused".into(),
                outcome: Some("not run: connection busy".into()),
                ..Default::default()
            };
            let told = crate::agent_steps::Told { sub: sentence, answer: e.to_json().to_string(), at: chrono::Local::now(), failed: false };
            crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| {
                s.push_told(connection, entry, told, cx);
            });
        }
    }
    refused
}

/// A file or table tab becomes `client`'s (open_file, adopt_file, table
/// tools): refused with `connection_busy` while another agent holds its
/// connection (14i); else its session holds the connection from now.
pub(crate) fn claim_file(client: ClientId, file: &Entity<jnana_query::QueryTab>, cx: &mut App) -> Result<(), AgentError> {
    let connection = file.read(cx).connection(cx);
    if let Some(connection) = connection {
        check_hold(client, connection, cx)?;
    }
    Hub::global(cx).update(cx, |h, cx| {
        h.add_file(client, file, cx);
        if let Some(connection) = connection {
            h.hold(client, connection, cx);
        }
    });
    Ok(())
}

/// What a refused agent's line says (canvas agent activity, Spec (d)), the
/// time local (IST here). `left`: when a holder that left did, and when
/// its hold frees.
fn busy_line(
    who: &str,
    holder: &str,
    connection: &str,
    since: chrono::DateTime<chrono::Utc>,
    left: Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>,
) -> String {
    if let Some((at, frees)) = left {
        return format!(
            "A {holder} session that left at {} still holds {connection} (it frees at {}), so nothing {who} asked ran here.",
            sessions::ist(at),
            sessions::ist(frees)
        );
    }
    let at = sessions::ist(since);
    let at = at.trim_end_matches(" IST");
    format!("{holder} holds {connection} since {at}, so nothing {who} asked ran here.")
}

/// Release on terminal `tab`'s strip: the session no longer has it.
pub fn forget_terminal(tab: &Entity<TerminalTab>, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| h.forget_terminal(tab, cx));
}

/// Whether terminal `tab` is the session's that holds its connection.
pub fn holds_terminal(tab: &Entity<TerminalTab>, cx: &App) -> bool {
    let Some(hub) = Hub::try_global(cx) else { return false };
    let hub = hub.read(cx);
    let connection = tab.read(cx).connection();
    hub.session_of_terminal(tab, cx).is_some_and(|token| hub.holds(&token, connection))
}

/// A terminal that remembers an agent (reopened, or re-tagged): its strip
/// offers Release only while that session holds the connection (14i).
pub fn sync_holds(tab: &Entity<TerminalTab>, cx: &mut App) {
    // Its agent's Always allow, for the chips and automatic commits.
    allow::sync_tab(tab, cx);
    // Before the agents service starts, the strip keeps what it remembers.
    if tab.read(cx).last_agent().is_none() || Hub::try_global(cx).is_none() {
        return;
    }
    let holds = holds_terminal(tab, cx);
    tab.update(cx, |t, cx| t.set_agent_holds(holds, cx));
}

/// 14k: an agent's terminal whose session expired (or never had one) and
/// that runs nothing: "Close finished agent terminals" closes it.
pub fn is_finished(tab: &Entity<TerminalTab>, cx: &App) -> bool {
    let t = tab.read(cx);
    if (t.agent().is_none() && t.last_agent().is_none()) || t.is_running() {
        return false;
    }
    let Some(hub) = Hub::try_global(cx) else { return true };
    let hub = hub.read(cx);
    match hub.session_of_terminal(tab, cx) {
        Some(token) => hub.sessions.get(&token).is_none_or(|s| s.expired(chrono::Utc::now())),
        None => true,
    }
}

/// A tab on `connection` closed (14i): sessions with nothing left there
/// let it go.
pub fn tabs_closed(connection: uuid::Uuid, terminals: &[Entity<TerminalTab>], files: &[Entity<jnana_query::QueryTab>], cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| h.recheck(connection, terminals, files, cx));
}

/// When this run of Jnana started (14j's "Jnana restarted at 16:49 IST").
pub(crate) fn started_at() -> chrono::DateTime<chrono::Utc> {
    static START: std::sync::OnceLock<chrono::DateTime<chrono::Utc>> = std::sync::OnceLock::new();
    *START.get_or_init(chrono::Utc::now)
}

/// Lets `name` in on `stream` (14j): it resumes `session` when it may,
/// else gets a new one; a resumed session's tabs come back as its own and
/// its next answer says so.
fn admit(name: String, path: String, session: Option<String>, peer: HelloPeer, stream: UnixStream, t: &Target, cx: &mut App) -> Welcome {
    let (client, session, resumed) = Hub::global(cx).update(cx, |h, cx| h.add(name, path, peer.folder, stream, session, cx));
    if resumed {
        let answer = resume::answer(client, &session, t, cx);
        Hub::global(cx).update(cx, |h, _| h.set_resumed(client, answer));
    }
    Welcome { client, session, resumed }
}

/// A client introduced itself: let it in when the user allowed it before
/// (same name, same program), else ask.
#[allow(clippy::too_many_arguments)]
fn hello(name: String, path: String, session: Option<String>, peer: HelloPeer, stream: UnixStream, reply: HelloReply, t: &Target, cx: &mut App) {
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
        let (n, p) = (name.clone(), path.clone());
        let welcome = admit(name, path, session, peer, stream, t, cx);
        // Board AN3/AN4: never a silent connect.
        let label = Hub::global(cx).read(cx).agent_label(welcome.client).unwrap_or_else(|| n.clone());
        cx.default_global::<ConnectedNews>().connected(&n, &p, label);
        let _ = reply.send(Ok(welcome));
        return;
    }
    // 14b, never silent: the hello is answered at once (needs_user) while
    // the dialog stays up; the next hello picks the answer up.
    drop((session, stream));
    let _ = reply.send(Err(ask_to_allow(name, path, &peer, t, cx)));
}

/// The refusal a hello hears while the user hasn't allowed the client:
/// `needs_user` (the dialog is up, or another one is in front), or
/// `declined` once when they said no.
fn ask_to_allow(name: String, path: String, peer: &HelloPeer, t: &Target, cx: &mut App) -> AgentError {
    let key = format!("client:{name}\n{path}");
    // 17g (decision 38): the dialog names the agent when its first call
    // was register, with its program and folder.
    let shown_as = ShownAs { agent: peer.agent.clone(), folder: peer.folder.as_ref().map(|f| f.display().to_string()) };
    let state = cx.default_global::<asks::Asks>().check(&key);
    let Ok(in_front) = t.window.update(cx, |_, window, cx| window.has_active_dialog(cx)) else {
        return err(Code::JnanaGone, "Jnana's window is closed");
    };
    match state {
        asks::Ask::Declined => return err(Code::Declined, format!("The user didn't allow {name} to use Jnana.")),
        asks::Ask::Asking if in_front => {}
        asks::Ask::Asking | asks::Ask::New => {
            cx.default_global::<asks::Asks>().forget(&key);
            if in_front {
                return asks::needs_error("dialog_open", format!("A dialog is open in Jnana. Once the user closes it, call again and Jnana asks them to allow {name}."));
            }
            cx.default_global::<asks::Asks>().start(&key);
            let shown = t.window.update(cx, |_, window, cx| approval_dialog(name.clone(), path, shown_as, key.clone(), window, cx));
            if shown.is_err() {
                cx.default_global::<asks::Asks>().forget(&key);
                return err(Code::JnanaGone, "Jnana's window is closed");
            }
        }
    }
    asks::needs_error("allow_client", format!("Jnana asks the user to allow {name} to use it. Call again (after retry_after_ms) once they have."))
}

// ---------------------------------------------------------------------------
// The approval dialog (mockup "First connection: allow the client")
// ---------------------------------------------------------------------------

/// 17g: how the dialog names the agent: its registered name, when its
/// first call was register, and the folder it runs in.
struct ShownAs {
    agent: Option<String>,
    folder: Option<String>,
}

/// The dialog's words (board AN2, crisp: "he just need to take an
/// action"): the title (the registered name, else the program's), the
/// program the hello came from, the one sentence, and the ⓘ's lines.
#[derive(Debug, PartialEq, Eq)]
struct DialogWords {
    title: String,
    /// The program's name; its path follows in mono ("Claude Code ·
    /// /usr/local/bin/claude").
    program_name: String,
    what: String,
    /// The title's ⓘ: everything else the dialog used to say.
    info: String,
}

/// AN2's one sentence.
const CAN_DO: &str = "It can read any connection; each write asks you.";

fn dialog_words(program: &str, shown_as: &ShownAs) -> DialogWords {
    let called = shown_as.agent.clone().unwrap_or_else(|| program.to_string());
    let mut info = vec![
        "Check that you started this program: the name is what it says it is; the path is where it really runs from.".to_string(),
    ];
    if let Some(f) = &shown_as.folder {
        info.push(format!("It works in {f}."));
    }
    info.push("Reads run in any tab, yours included. Each write asks you first, unless you Always allow its writes. A read-only connection refuses its writes.".into());
    info.push("It never sees your passwords. Each statement shows its name and reason where it runs.".into());
    info.push("Change this later in Preferences › Agents.".into());
    DialogWords { title: format!("Allow {called} to use Jnana?"), program_name: program.to_string(), what: CAN_DO.into(), info: info.join("\n") }
}

/// A key's hint inside a dialog button ("↵", "Esc"), faded like the
/// write card's.
fn key_hint(key: &'static str) -> impl IntoElement {
    div().ml_1p5().text_xs().opacity(0.72).child(key)
}

/// The dialog only records the answer (14b): the client hears it at its
/// next hello. The answer is kept for the program (`name`, `path`); the
/// agent's name is only shown (decision 38).
fn approval_dialog(name: String, path: String, shown_as: ShownAs, key: String, window: &mut Window, cx: &mut App) {
    let width = rems(27.5).to_pixels(window.rem_size());
    window.activate_window();
    let words = dialog_words(&name, &shown_as);
    let title: SharedString = words.title.into();
    let info: SharedString = words.info.into();
    let what: SharedString = words.what.into();
    let program_name: SharedString = format!("{} · ", words.program_name).into();
    let program: SharedString = if path.is_empty() { "Jnana couldn't read which program this is".into() } else { path.clone().into() };
    window.open_dialog(cx, move |dialog, _, cx| {
        // Each way of answering records once: a button, Esc or ↵.
        let record = |allow: bool| {
            let (key, name, path) = (key.clone(), name.clone(), path.clone());
            move |cx: &mut App| answer_client(allow, &key, &name, &path, cx)
        };
        let (no, yes, no_key, yes_key) = (record(false), record(true), record(false), record(true));
        let theme = cx.theme();
        // Only its buttons and keys close it: the agent waits for an answer.
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .overlay_closable(false)
            .on_cancel(move |_, _, cx| {
                no_key(cx);
                true
            })
            .on_ok(move |_, _, cx| {
                yes_key(cx);
                true
            })
            .title(h_flex().items_center().gap_2().child(title.clone()).child(jnana_ui::InfoMark::new("agent-allow-info", info.clone())))
            .child(
                v_flex()
                    .gap_3p5()
                    .text_sm()
                    .child(
                        h_flex()
                            .min_w_0()
                            .text_color(theme.muted_foreground)
                            .child(div().flex_none().child(program_name.clone()))
                            .child(div().min_w_0().truncate().font_family(theme.mono_font_family.clone()).text_xs().child(program.clone())),
                    )
                    .child(div().child(what.clone())),
            )
            .footer(
                DialogFooter::new()
                    .w_full()
                    .child(div().flex_1())
                    .child(Button::new("agent-deny").outline().label("Don’t allow").child(key_hint("Esc")).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        no(cx);
                    }))
                    .child(Button::new("agent-allow").primary().label("Allow").child(key_hint("↵")).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        yes(cx);
                    })),
            )
    });
}

/// The first connect's answer, kept for the program (`name`, `path`):
/// Allow lists it in Preferences › Agents (it connects at its next hello);
/// Don't allow refuses it once.
fn answer_client(allow: bool, key: &str, name: &str, path: &str, cx: &mut App) {
    cx.default_global::<asks::Asks>().answered(key, allow);
    if !allow {
        return;
    }
    // The dialog was the notice: its next hello shows no toast.
    cx.default_global::<ConnectedNews>().skip_next(name, path);
    let client = AllowedClient {
        name: name.to_string(),
        path: path.to_string(),
        allowed_at: chrono::Utc::now().to_rfc3339(),
        last_seen: Some(chrono::Utc::now().to_rfc3339()),
        always_allow: false,
    };
    AppPrefs::update(cx, move |p| {
        p.agents.clients.retain(|c| !(c.name == client.name && c.path == client.path));
        p.agents.clients.push(client);
    });
}

/// Board AN3/AN4: each connect of an allowed agent is told once, "{agent}
/// connected": a toast while Jnana is in front, else a macOS notification.
/// The hello queues it; the workspace's tick shows it.
#[derive(Default)]
pub struct ConnectedNews {
    queued: Vec<String>,
    /// Programs whose next connect follows the first connect's Allow.
    skip: std::collections::HashSet<String>,
}

impl Global for ConnectedNews {}

impl ConnectedNews {
    fn skip_next(&mut self, name: &str, path: &str) {
        self.skip.insert(format!("{name}\n{path}"));
    }

    /// An allowed agent connected, shown as `label`.
    pub(crate) fn connected(&mut self, name: &str, path: &str, label: String) {
        if !self.skip.remove(&format!("{name}\n{path}")) {
            self.queued.push(label);
        }
    }

    /// The connects not told yet, oldest first.
    pub fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.queued)
    }
}

/// "Qa21Bot connected" (board AN3, AN4).
pub fn connected_line(agent: &str) -> String {
    format!("{agent} connected")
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

/// Board AG: an agent has connected since Jnana started (connected now,
/// or left since).
pub fn ever_connected(cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|h| h.read(cx).ever_connected)
}

/// The name and connection of a connected agent other than on
/// `connection` (board AG, AGL8: "Qa3Bot is connected, on Maria"): the
/// connection it holds, when it holds one.
pub fn connected_elsewhere(connection: uuid::Uuid, cx: &App) -> Option<(String, Vec<uuid::Uuid>)> {
    let hub = Hub::try_global(cx)?;
    let h = hub.read(cx);
    let s = h.sessions.all().iter().find(|s| s.held_by.is_some())?;
    // QA Run 12 item 5: every connection it is on (what it holds and where
    // its terminals are), in that order, never just the first.
    let mut on: Vec<uuid::Uuid> = Vec::new();
    let terminals = s.held_by.map(|client| h.terminals(client)).unwrap_or_default();
    for c in s.holds.iter().map(|(c, _)| *c).chain(terminals.iter().map(|t| t.read(cx).connection())) {
        if c != connection && !on.contains(&c) {
            on.push(c);
        }
    }
    Some((s.label().to_string(), on))
}

#[doc(hidden)]
/// Tests: as if an agent had connected this run.
#[cfg(any(test, feature = "test-support"))]
pub fn set_ever_connected_for_test(cx: &mut App) {
    let hub = match Hub::try_global(cx) {
        Some(hub) => hub,
        None => {
            let hub = cx.new(|_| Hub::default());
            cx.set_global(GlobalHub(hub.clone()));
            hub
        }
    };
    hub.update(cx, |h, cx| {
        h.ever_connected = true;
        cx.notify();
    });
    cx.refresh_windows();
}

/// `session`: the agent status of the connection in front (canvas
/// agent-status: "Claude Code · active on Local Postgres", "… not
/// connected · holds Local Postgres"), which the pill says when given. A
/// session that left still holding shows the pill without Disconnect.
/// `agent_txn`: "Qa21Bot has a transaction open on Shop" while the front
/// connection's agent has its own transaction open (board LN6).
/// The status bar's words for an agent's wait (board LN4/LN7).
pub(crate) fn status_wait_words(agent: &str, conn: &str, commit: bool) -> String {
    if commit { format!("{agent} is waiting for your Commit or Roll back on {conn}") } else { format!("{agent} is waiting for your OK on {conn}") }
}

/// `front`: the connection in front, whose wait the pill names first.
pub fn status_pill(
    session: Option<(String, jnana_ui::AgentTone)>,
    agent_txn: Option<String>,
    front: Option<uuid::Uuid>,
    open: impl Fn(&mut gpui_kit::Window, &mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let hub = Hub::try_global(cx)?;
    // 17g: the agents by their registered names.
    let names = hub.read(cx).connected_labels();
    if names.is_empty() {
        let (text, tone) = session.filter(|(_, tone)| *tone == jnana_ui::AgentTone::Left)?;
        let theme = cx.theme();
        return Some(
            h_flex()
                .id("agent-status")
                .px_2()
                .mx_1()
                .gap_1p5()
                .rounded(theme.radius)
                .bg(theme.selection)
                .text_xs()
                .text_color(theme.foreground)
                .child(jnana_ui::agent_status::agent_dot(tone, 0.375, cx))
                .child(text)
                .into_any_element(),
        );
    }
    let first = names.first()?.clone();
    let theme = cx.theme();
    // A write waiting for the user's OK (phase 10) or an agent waiting on
    // the user's Commit (14a, board LN4: the Commit bar's words) says so,
    // and where. Run 6 (LN7): the front connection's wait first, as header
    // line 2 names it; another connection's only when the front has none.
    let waiting = crate::agent_steps::AgentSteps::try_global(cx).and_then(|s| s.read(cx).wait_first(front)).map(|(id, agent, commit)| {
        let conn = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        let agent = if agent.is_empty() { first.clone() } else { shown_name(Some(id), &agent, cx) };
        status_wait_words(&agent, &conn, commit)
    });
    // Board LN6: else the agent's own open transaction on the front
    // connection, nobody waiting: the ring, muted words.
    let txn = agent_txn.filter(|_| waiting.is_none());
    // A waiting OK or Commit anywhere comes first; else the front
    // connection's session status.
    let tone = match (&waiting, &session) {
        (Some(_), _) => jnana_ui::AgentTone::Waiting,
        (None, Some((_, tone))) => *tone,
        (None, None) => jnana_ui::AgentTone::Active,
    };
    let text: SharedString = match (waiting.as_ref().or(txn.as_ref()), &session, names.len()) {
        (Some(w), _, _) => w.clone().into(),
        (None, Some((s, _)), 1) => s.clone().into(),
        (None, _, 1) => format!("{first} connected").into(),
        (None, _, n) => format!("{n} agents connected").into(),
    };
    let dot = match &txn {
        Some(_) => jnana_ui::StateMark::new(jnana_ui::MarkKind::Uncommitted).tight().into_any_element(),
        None => jnana_ui::agent_status::agent_dot(tone, 0.375, cx).into_any_element(),
    };
    let muted = cx.theme().muted_foreground;
    // 17g (entry points board): the agent's mark in the pill opens its
    // AgentDetails, when the pill speaks of one agent.
    let details = (names.len() == 1).then(|| jnana_ui::agent_details("agent-pill", &first, cx).trigger(jnana_ui::AgentTrigger::Mark));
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
            .children(details)
            // Phase 20 (EP4): the dot and the words open the Agent panel,
            // with the step waiting for the user selected, its terminal in
            // front and its block flashed. Disconnect stays its own button.
            .child(
                h_flex()
                    .id("agent-status-open")
                    .test_support()
                    .aria_label(text.clone())
                    .gap_1p5()
                    .items_center()
                    .cursor_pointer()
                    .child(dot)
                    .child(div().when(txn.is_some(), |d| d.text_color(muted)).child(text.clone()))
                    .on_click(move |_, window, cx| open(window, cx)),
            )
            .child(Button::new("agent-disconnect").outline().xsmall().label("Disconnect").on_click(move |_, _, cx| {
                Hub::global(cx).update(cx, |h, cx| h.disconnect_all(cx));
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

#[cfg(test)]
mod tests {
    /// 14i (canvas Busy): the Activity line when an agent is refused.
    #[test]
    fn a_refused_agent_leaves_the_busy_line() {
        let since = chrono::DateTime::parse_from_rfc3339("2026-12-08T11:22:00Z").unwrap().with_timezone(&chrono::Utc);
        assert_eq!(super::busy_line("Codex", "Claude Code", "Local Postgres", since, None), "Claude Code holds Local Postgres since 16:52, so nothing Codex asked ran here.");
        // A holder that left: when it left and when it frees.
        let left = Some((since + chrono::Duration::minutes(1), since + chrono::Duration::minutes(16)));
        assert_eq!(
            super::busy_line("Claude Code", "Claude Code", "Local Oracle", since, left),
            "A Claude Code session that left at 16:53 IST still holds Local Oracle (it frees at 17:08 IST), so nothing Claude Code asked ran here."
        );
    }

    /// 17g (decision 38): the first-connection dialog names an agent that
    /// registered first, with its program and folder; else the program.
    #[test]
    fn the_first_connection_dialog_names_a_registered_agent() {
        let named = super::dialog_words("Claude Code", &super::ShownAs { agent: Some("RaviBot".into()), folder: Some("/home/ravi/shop".into()) });
        assert_eq!(named.title, "Allow RaviBot to use Jnana?");
        assert_eq!(named.program_name, "Claude Code");
        // Board AN2: one sentence; the rest in the title's ⓘ.
        assert_eq!(named.what, "It can read any connection; each write asks you.");
        assert!(named.info.contains("It works in /home/ravi/shop."));
        assert!(named.info.contains("Change this later in Preferences › Agents."));
        assert!(!named.info.contains("agent mode") && !named.what.contains("agent mode"), "no agent mode anywhere");
        let plain = super::dialog_words("Claude Code", &super::ShownAs { agent: None, folder: None });
        assert_eq!(plain.title, "Allow Claude Code to use Jnana?");
        assert!(!plain.info.contains("It works in"));
    }

    /// Board AN3: every connect is told once, except the one right after
    /// the first connect's Allow (the dialog told it).
    #[test]
    fn each_connect_is_told_once_but_not_right_after_allow() {
        let mut news = super::ConnectedNews::default();
        news.connected("Claude Code", "/usr/local/bin/claude", "Qa21Bot".into());
        assert_eq!(news.take(), vec!["Qa21Bot".to_string()]);
        assert!(news.take().is_empty(), "told once");
        news.skip_next("Claude Code", "/usr/local/bin/claude");
        news.connected("Claude Code", "/usr/local/bin/claude", "Qa21Bot".into());
        assert!(news.take().is_empty(), "the Allow was the notice");
        news.connected("Claude Code", "/usr/local/bin/claude", "Qa21Bot".into());
        assert_eq!(news.take().len(), 1, "every connect after that");
        assert_eq!(super::connected_line("Qa21Bot"), "Qa21Bot connected");
    }
}
