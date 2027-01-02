//! Where things stand for an agent (`now`) and what happened since its
//! previous answer (`since_last_call`), read at the moment of answering: one
//! collector, one cursor per session.
//!
//! Only facts about the connections and tabs the session works in: never its
//! user's SQL or values, and nothing of work elsewhere.
//!
//! Not here: the rest of an answer's state (the parent: `connection_state`,
//! `transaction`, `app_state`), and what a call says of what it did itself.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use chrono::{DateTime, Local};
use gpui_kit::{App, Entity, EntityId, Global, Subscription};
use jnana_connections::{ConnectionRegistry, ProfileStore, SessionKey};
use jnana_query::QueryTab;
use jnana_terminal::TerminalTab;
use jnana_ui::AppPrefs;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::super::handles::Kind as Handle;
use super::super::tools::Res;
use super::super::wait_tools::{Ended, OUTCOME_UNKNOWN};
use super::super::{ClientId, Hub, Target, sessions};

/// Events said in one answer; earlier ones are counted.
const LISTED: usize = 15;
/// Events kept for a session that isn't asking.
const KEPT: usize = 100;
/// Tabs listed in `now`.
const TABS: usize = 6;

/// What an event changed, to tell a call's own doing from news.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Closed,
    Reopened,
    Released,
    Renamed,
    Edited,
    Query,
    Shows,
    Connection,
    Access,
    Stopped,
    Answered,
    Held,
    Ended,
}

struct Event {
    seq: u64,
    at: DateTime<Local>,
    /// "user", "agent", "jnana" or "server".
    by: &'static str,
    what: String,
    place: String,
    kind: What,
    /// The tab it happened in; `None` for a connection's.
    tab: Option<u64>,
}

#[derive(Clone, PartialEq)]
struct TabSeen {
    title: String,
    /// A hash of a file's text: the text itself is never kept.
    text: u64,
    /// A hash of a table tab's filters, sort and limit.
    query: u64,
    /// The table a table tab shows.
    shows: Option<String>,
    waits: bool,
    /// The newest run was cancelled.
    cancelled: bool,
}

#[derive(Clone, PartialEq)]
struct ConnSeen {
    name: String,
    state: &'static str,
    read_only: bool,
    always: bool,
    mine: bool,
}

#[derive(Default)]
struct Seen {
    tabs: BTreeMap<u64, TabSeen>,
    connections: BTreeMap<Uuid, ConnSeen>,
}

#[derive(Default)]
struct Session {
    seen: Option<Seen>,
    events: Vec<Event>,
    /// Titles of tabs seen closed, to say one is back.
    closed: Vec<String>,
    /// The tab the session last worked in.
    worked: Option<u64>,
    /// Every tab a call of the session has named.
    used: HashSet<u64>,
}

#[derive(Default)]
struct News {
    seq: u64,
    sessions: HashMap<String, Session>,
    watched: HashMap<EntityId, Subscription>,
    queued: bool,
}
impl Global for News {}

/// Follows what can change, so that an event has the time it happened.
/// Called from `agents::start`.
pub(in crate::agents) fn start(t: &Target, cx: &mut App) {
    let registry = ConnectionRegistry::global(cx);
    let target = t.clone();
    cx.observe(&registry, move |_, cx| later(&target, cx)).detach();
    let target = t.clone();
    cx.observe_global::<AppPrefs>(move |cx| later(&target, cx)).detach();
    if let Some(profiles) = ProfileStore::try_global(cx) {
        let target = t.clone();
        cx.observe(&profiles, move |_, cx| later(&target, cx)).detach();
    }
    if let Some(hub) = Hub::try_global(cx) {
        let target = t.clone();
        cx.observe(&hub, move |_, cx| later(&target, cx)).detach();
    }
}

/// One look for any number of changes in one update.
fn later(t: &Target, cx: &mut App) {
    if std::mem::replace(&mut cx.default_global::<News>().queued, true) {
        return;
    }
    let t = t.clone();
    cx.defer(move |cx| {
        cx.default_global::<News>().queued = false;
        look(&t, cx);
    });
}

/// The tabs the session works in: its own, and those of the user's it has
/// named in a call. Never the rest of the window.
fn tabs_of(client: ClientId, t: &Target, cx: &App) -> (Vec<Entity<TerminalTab>>, Vec<Entity<QueryTab>>) {
    let Some(hub) = Hub::try_global(cx) else { return Default::default() };
    let hub = hub.read(cx);
    let (mut terminals, mut files) = (hub.terminals(client), hub.files(client));
    let used = hub.session_token(client).and_then(|token| cx.try_global::<News>()?.sessions.get(&token).map(|s| &s.used));
    if let (Some(used), Some(ws)) = (used, t.startup.read(cx).workspace()) {
        let ws = ws.read(cx);
        for tab in ws.terminal_tabs() {
            if used.contains(&tab.entity_id().as_u64()) && !terminals.contains(&tab) {
                terminals.push(tab);
            }
        }
        for tab in ws.all_query_tabs() {
            if used.contains(&tab.entity_id().as_u64()) && !files.contains(&tab) {
                files.push(tab);
            }
        }
    }
    (terminals, files)
}

fn hash(of: impl std::hash::Hash) -> u64 {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

fn terminal_seen(tab: &Entity<TerminalTab>, cx: &App) -> TabSeen {
    let t = tab.read(cx);
    TabSeen {
        title: t.title().to_string(),
        text: 0,
        query: 0,
        shows: None,
        waits: t.awaits_approval() || t.confirming(),
        cancelled: t.blocks().last().is_some_and(|b| b.mark == jnana_terminal::Mark::Cancelled),
    }
}

fn file_seen(tab: &Entity<QueryTab>, cx: &App) -> TabSeen {
    let f = tab.read(cx);
    let table = f.is_table_tab();
    let controls = f.results_controls().read(cx);
    let q = controls.query();
    TabSeen {
        title: f.title().to_string(),
        text: if table { 0 } else { hash(f.sql(cx)) },
        query: if table { hash(format!("{:?}{}{:?}{:?}", q.filters, q.any, q.sorts, q.limit)) } else { 0 },
        shows: f.table_target().map(|t| format!("{}.{}", t.schema(), t.name())),
        waits: f.confirming().is_some() || f.delete_asking().is_some() || controls.agent_asking(),
        cancelled: false,
    }
}

fn access(connection: Uuid, program: &str, cx: &App) -> (bool, bool) {
    let read_only = ConnectionRegistry::global(cx).read(cx).profile(connection).is_some_and(|p| p.read_only);
    let always = AppPrefs::global(cx).prefs().agents.allowed(program, jnana_db::AllowKind::Writes).is_some();
    (read_only, always)
}

fn see(client: ClientId, token: &str, program: &str, t: &Target, cx: &App) -> Seen {
    let (terminals, files) = tabs_of(client, t, cx);
    let mut seen = Seen::default();
    let mut connections = Vec::new();
    for tab in &terminals {
        seen.tabs.insert(tab.entity_id().as_u64(), terminal_seen(tab, cx));
        connections.push(tab.read(cx).connection());
    }
    for tab in &files {
        seen.tabs.insert(tab.entity_id().as_u64(), file_seen(tab, cx));
        connections.extend(tab.read(cx).connection(cx));
    }
    for id in connections {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let Some(name) = registry.profile(id).map(|p| p.display_name()) else { continue };
        let (read_only, always) = access(id, program, cx);
        let mine = Hub::try_global(cx).is_some_and(|h| h.read(cx).holds(token, id));
        seen.connections.insert(id, ConnSeen { name, state: super::connection_word(id, cx).0, read_only, always, mine });
    }
    seen
}

/// Reads every connected session's tabs and connections and notes what
/// changed since the last look.
fn look(t: &Target, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let clients: Vec<(ClientId, String, String)> = {
        let h = hub.read(cx);
        h.clients.iter().filter_map(|c| Some((c.id, h.session_token(c.id)?, c.name.clone()))).collect()
    };
    let open: HashSet<u64> = t
        .startup
        .read(cx)
        .workspace()
        .map(|ws| {
            let ws = ws.read(cx);
            ws.terminal_tabs().iter().map(|x| x.entity_id().as_u64()).chain(ws.all_query_tabs().iter().map(|x| x.entity_id().as_u64())).collect()
        })
        .unwrap_or_default();
    for (client, token, program) in clients {
        watch(client, t, cx);
        let mut seen = see(client, &token, &program, t, cx);
        let at = Local::now();
        let mut found: Vec<(&'static str, String, String, What, Option<u64>)> = Vec::new();
        // Taken out while the rest is read, and put back below.
        let session = cx.default_global::<News>().sessions.entry(token.clone()).or_default();
        let (was, mut closed) = (session.seen.take(), std::mem::take(&mut session.closed));
        let Some(was) = was else {
            session.seen = Some(seen);
            session.closed = closed;
            continue;
        };
        for (id, old) in &was.tabs {
            let place = old.title.clone();
            let Some(new) = seen.tabs.get(id) else {
                if open.contains(id) {
                    found.push(("user", "is no longer yours: it is the user's now".into(), place, What::Released, Some(*id)));
                } else {
                    closed.push(old.title.clone());
                    found.push(("user", "closed the tab".into(), place, What::Closed, Some(*id)));
                }
                continue;
            };
            if new.title != old.title {
                found.push(("user", format!("renamed the tab to {}", new.title), place.clone(), What::Renamed, Some(*id)));
            }
            if new.text != old.text {
                found.push(("user", "edited the file".into(), place.clone(), What::Edited, Some(*id)));
            }
            if new.shows != old.shows {
                let table = new.shows.as_deref().unwrap_or("nothing");
                found.push(("user", format!("followed to {table} in the table tab"), place.clone(), What::Shows, Some(*id)));
            } else if new.query != old.query {
                found.push(("user", "changed the table's filter, sort or limit".into(), place.clone(), What::Query, Some(*id)));
            }
            if old.waits && !new.waits {
                found.push(("user", "answered or closed what waited for them".into(), place.clone(), What::Answered, Some(*id)));
            }
            if new.cancelled && !old.cancelled {
                found.push(("user", "stopped a run".into(), place, What::Stopped, Some(*id)));
            }
        }
        for (id, new) in &seen.tabs {
            if !was.tabs.contains_key(id)
                && let Some(ix) = closed.iter().position(|title| *title == new.title)
            {
                closed.remove(ix);
                found.push(("user", "reopened the tab".into(), new.title.clone(), What::Reopened, Some(*id)));
            }
        }
        for (id, new) in &mut seen.connections {
            let Some(old) = was.connections.get(id) else { continue };
            // Connecting is on the way somewhere: said once it gets there.
            if new.state == "connecting" || new.state == "waiting_for_keychain" {
                new.state = old.state;
            }
            let place = new.name.clone();
            if new.state != old.state {
                let automatic = ConnectionRegistry::global(cx).read(cx).profile(*id).is_some_and(|p| p.reconnect == jnana_db::ReconnectMode::Automatic);
                let (by, what) = match (old.state, new.state) {
                    (_, "lost") => ("server", "the session was lost".to_string()),
                    ("lost", "connected") if automatic => ("jnana", "reconnected".to_string()),
                    (_, "connected") => ("user", "connected".to_string()),
                    (_, "not_connected") => ("user", "disconnected".to_string()),
                    (_, "failed") => ("server", "connecting failed".to_string()),
                    (_, state) => ("jnana", format!("the connection is now {state}")),
                };
                found.push((by, what, place.clone(), What::Connection, None));
            }
            if new.read_only != old.read_only {
                let to = if new.read_only { "on" } else { "off" };
                found.push(("user", format!("switched read-only {to}"), place.clone(), What::Access, None));
            }
            if new.always != old.always {
                let to = if new.always { "on" } else { "off" };
                found.push(("user", format!("switched Always allow {to}"), place.clone(), What::Access, None));
            }
            if old.mine && !new.mine {
                let holder = hub.read(cx).holder(Some(client), *id).filter(|h| !h.2);
                if let Some((other, ..)) = holder {
                    found.push(("agent", format!("another agent ({other}) took the connection"), place, What::Held, None));
                }
            }
        }
        for (by, what, place, kind, tab) in found {
            note(&token, Event { seq: 0, at, by, what, place, kind, tab }, cx);
        }
        if let Some(session) = cx.default_global::<News>().sessions.get_mut(&token) {
            session.seen = Some(seen);
            session.closed = closed;
        }
    }
}

/// Watches the session's tabs, so what happens in them is timed.
fn watch(client: ClientId, t: &Target, cx: &mut App) {
    let (terminals, files) = tabs_of(client, t, cx);
    for tab in terminals {
        let id = tab.entity_id();
        if cx.try_global::<News>().is_none_or(|n| !n.watched.contains_key(&id)) {
            let target = t.clone();
            let watching = cx.observe(&tab, move |_, cx| later(&target, cx));
            cx.default_global::<News>().watched.insert(id, watching);
        }
    }
    for tab in files {
        let id = tab.entity_id();
        if cx.try_global::<News>().is_none_or(|n| !n.watched.contains_key(&id)) {
            let target = t.clone();
            let watching = cx.observe(&tab, move |_, cx| later(&target, cx));
            cx.default_global::<News>().watched.insert(id, watching);
        }
    }
}

fn note(token: &str, mut event: Event, cx: &mut App) {
    let news = cx.default_global::<News>();
    news.seq += 1;
    event.seq = news.seq;
    let events = &mut news.sessions.entry(token.to_string()).or_default().events;
    // One line for a burst of the same change (typing in a file).
    if let Some(last) = events.last_mut()
        && last.kind == event.kind
        && last.tab == event.tab
        && last.place == event.place
        && last.what == event.what
    {
        (last.at, last.seq) = (event.at, event.seq);
        return;
    }
    events.push(event);
    if events.len() > KEPT {
        events.remove(0);
    }
}

/// A transaction ended in one of the sessions' tabs (`wait_tools` records
/// how, and by whom).
pub(in crate::agents) fn transaction_ended(key: SessionKey, e: &Ended, t: &Target, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let clients: Vec<(ClientId, String)> = {
        let h = hub.read(cx);
        h.clients.iter().filter_map(|c| Some((c.id, h.session_token(c.id)?))).collect()
    };
    let writes = match e.writes {
        Some(1) => "1 write".to_string(),
        Some(n) => format!("{n} writes"),
        None => "writes".to_string(),
    };
    for (client, token) in clients {
        let (terminals, files) = tabs_of(client, t, cx);
        let tab = terminals
            .iter()
            .find(|x| x.read(cx).session_key() == Some(key))
            .map(|x| (x.entity_id().as_u64(), x.read(cx).title().to_string()))
            .or_else(|| files.iter().find(|x| x.read(cx).session_key(cx) == Some(key)).map(|x| (x.entity_id().as_u64(), x.read(cx).title().to_string())));
        let Some((id, place)) = tab else { continue };
        let server = e.why.as_deref().is_some_and(|w| super::super::wait_tools::done_by_server(w).is_some());
        let (by, what) = match e.status {
            OUTCOME_UNKNOWN => ("server", format!("whether {writes} were committed is not known")),
            status => {
                let by = match e.ended_by {
                    "user" => "user",
                    "agent" => "agent",
                    _ if server => "server",
                    _ => "jnana",
                };
                let verb = if status == "committed" { "committed" } else { "rolled back" };
                let why = e.why.as_deref().map(|w| format!(": {w}")).unwrap_or_default();
                (by, format!("{verb} the open transaction ({writes}){why}"))
            }
        };
        note(&token, Event { seq: 0, at: e.at, by, what, place, kind: What::Ended, tab: Some(id) }, cx);
    }
}

/// Called before a tool runs: what happened until now is news. The mark for
/// [`own`].
pub(in crate::agents) fn before(t: &Target, cx: &mut App) -> u64 {
    look(t, cx);
    cx.default_global::<News>().seq
}

/// What a call of `tool` can itself have changed in its tab.
fn does(tool: &str) -> &'static [What] {
    use What::*;
    match tool {
        "edit_file" | "save_file" => &[Edited, Renamed],
        "rename" | "rename_file" | "move_file" => &[Renamed, Closed, Reopened],
        "delete_file" | "release_file" => &[Closed, Released, Held],
        "open_file" | "open_table" | "open_terminal" => &[Reopened, Connection, Shows, Query, Edited, Renamed],
        "table_query" | "table_read" | "table_edit" | "table_mark" => &[Query, Shows, Connection, Answered, Stopped, Reopened],
        "table_commit" | "table_rollback" => &[Query, Connection, Answered],
        "run" | "run_file" | "ask_to_run" => &[Connection, Answered, Stopped, Reopened, Edited],
        "reconnect" => &[Connection],
        "stop" => &[Stopped, Answered],
        _ => &[],
    }
}

/// The tabs a call names, or its answer does.
fn named(client: ClientId, args: &Value, result: &Res, cx: &App) -> Vec<u64> {
    let Some(hub) = Hub::try_global(cx) else { return Vec::new() };
    let hub = hub.read(cx);
    let of = |v: &Value| {
        [("terminal", Handle::Terminal), ("file", Handle::File)]
            .iter()
            .filter_map(|(key, kind)| {
                let said = v.get(*key)?;
                said.as_u64().or_else(|| hub.resolve_handle(client, *kind, said.as_str()?))
            })
            .collect::<Vec<_>>()
    };
    let mut ids = of(args);
    if let Ok(v) = result {
        ids.extend(of(v));
    }
    ids
}

/// Called after a tool ran: what this call did itself isn't news.
pub(in crate::agents) fn own(client: ClientId, tool: &str, args: &Value, result: &Res, mark: u64, t: &Target, cx: &mut App) {
    let Some(token) = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client)) else { return };
    let tabs = named(client, args, result, cx);
    // The tabs it named are ones it works in from now: seen before the look
    // that follows, so their next change has something to differ from.
    cx.default_global::<News>().sessions.entry(token.clone()).or_default().used.extend(&tabs);
    look(t, cx);
    let kinds = does(tool);
    let Some(session) = cx.default_global::<News>().sessions.get_mut(&token) else { return };
    session.events.retain(|e| {
        let mine = e.by == "agent" && e.kind != What::Held
            || kinds.contains(&e.kind) && (tabs.is_empty() || e.tab.is_none_or(|id| tabs.contains(&id)));
        e.seq <= mark || !mine
    });
    if let Some(id) = tabs.first() {
        session.worked = Some(*id);
    }
}

fn said(e: &Event) -> Value {
    json!({ "at": sessions::clock_s(e.at), "by": e.by, "what": e.what, "where": e.place })
}

/// For a code run's step: what happened in the tab it works in since `since`
/// (the run's start). The run's own answer still says it.
pub(in crate::agents) fn for_step(client: ClientId, args: &Value, result: &Res, since: DateTime<Local>, t: &Target, cx: &mut App) -> Option<Value> {
    look(t, cx);
    let token = Hub::try_global(cx)?.read(cx).session_token(client)?;
    let tabs = named(client, args, result, cx);
    let events: Vec<Value> = cx
        .try_global::<News>()?
        .sessions
        .get(&token)?
        .events
        .iter()
        .filter(|e| e.at >= since && e.tab.is_some_and(|id| tabs.contains(&id)))
        .map(said)
        .collect();
    (!events.is_empty()).then_some(Value::Array(events))
}

/// `now`: the connections, tabs, transactions and questions of `client`'s
/// session. `listed`: the answer's `app_state` already lists connections and
/// tabs, so they aren't said twice.
fn now(client: ClientId, listed: bool, t: &Target, cx: &mut App) -> Value {
    let Some(hub) = Hub::try_global(cx) else { return Value::Null };
    let (token, program) = {
        let h = hub.read(cx);
        (h.session_token(client).unwrap_or_default(), h.client_name(client).unwrap_or_default())
    };
    let (terminals, files) = tabs_of(client, t, cx);
    let mut out = Map::new();

    let mut connections: Vec<Uuid> = terminals.iter().map(|x| x.read(cx).connection()).chain(files.iter().filter_map(|x| x.read(cx).connection(cx))).collect();
    connections.sort();
    connections.dedup();
    let entries: Vec<Value> = connections
        .into_iter()
        .filter_map(|id| {
            let p = ConnectionRegistry::global(cx).read(cx).profile(id)?.clone();
            let (read_only, always) = access(id, &program, cx);
            let mut e = json!({
                "name": p.display_name(),
                "engine": format!("{:?}", p.engine).to_lowercase(),
                "state": super::connection_word(id, cx).0,
                "access": if read_only { "read_only" } else if always { "always_allow" } else { "ask_writes" },
            });
            if read_only {
                e["read_only"] = json!(true);
            }
            if p.environment == Some(jnana_db::Environment::Production) {
                e["production"] = json!(true);
            }
            Some(e)
        })
        .collect();

    // Each tab: id, title, kind, running, open transaction, what waits.
    let mut tabs: Vec<(u64, Handle, String, &'static str, bool, Option<Value>, Option<&'static str>)> = Vec::new();
    for tab in &terminals {
        let x = tab.read(cx);
        let waits = if x.awaits_approval() { Some("a write card") } else { x.confirming().then_some("a confirmation") };
        let open = super::super::tools::transaction_in(x, cx);
        tabs.push((tab.entity_id().as_u64(), Handle::Terminal, x.title().to_string(), "terminal", x.is_running(), open, waits));
    }
    for tab in &files {
        let f = tab.read(cx);
        let waits = if f.confirming().is_some() {
            Some("a confirmation")
        } else if f.delete_asking().is_some() || f.results_controls().read(cx).agent_asking() {
            Some("a write card")
        } else {
            None
        };
        let open = f.connection(cx).and_then(|c| super::super::tools::transaction_of(f.session_key(cx), c, cx));
        let kind = if f.is_table_tab() { "table" } else { "file" };
        tabs.push((tab.entity_id().as_u64(), Handle::File, f.title().to_string(), kind, f.is_running(), open, waits));
    }

    let transactions: Vec<Value> = tabs
        .iter()
        .filter_map(|(_, _, title, .., open, _)| {
            let open = open.as_ref().filter(|o| o["open"] == true)?;
            let by = match open["opened_by"].as_str() {
                Some("agent") => "you",
                Some("user") => "user",
                _ => "not known",
            };
            let next = open["next"].as_str().unwrap_or("COMMIT or ROLLBACK");
            Some(json!({ "where": title, "by": by, "writes": open["writes"], "rows": open["rows_changed"], "next": next }))
        })
        .collect();
    let waiting: Vec<Value> = tabs.iter().filter_map(|(_, _, title, .., waits)| waits.map(|w| json!(format!("{w} in {title}")))).collect();
    let running = tabs.iter().any(|tab| tab.4);

    if listed {
        out.insert("connections_and_tabs".into(), json!("in app_state"));
    } else {
        if !entries.is_empty() {
            out.insert("connections".into(), Value::Array(entries));
        }
        let worked = cx.try_global::<News>().and_then(|n| n.sessions.get(&token)).and_then(|s| s.worked);
        // The one worked in is always listed.
        tabs.sort_by_key(|tab| Some(tab.0) != worked);
        let more = tabs.len().saturating_sub(TABS);
        let listed: Vec<Value> = tabs
            .iter()
            .take(TABS)
            .map(|(id, kind_of, title, kind, running, ..)| {
                let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, *kind_of, *id));
                let mut e = json!({ "handle": handle, "title": title, "kind": kind });
                if *running {
                    e["running"] = json!(true);
                }
                e
            })
            .collect();
        if let (Some(first), Some(worked)) = (listed.first(), worked)
            && tabs.first().is_some_and(|tab| tab.0 == worked)
        {
            out.insert("worked_in".into(), first["handle"].clone());
        }
        if !listed.is_empty() {
            out.insert("tabs".into(), Value::Array(listed));
        }
        if more > 0 {
            out.insert("more_tabs".into(), json!(more));
        }
    }
    let transactions = match (transactions.is_empty(), running) {
        (true, false) => json!("none"),
        (true, true) => json!("none open; a statement is still running"),
        (false, _) => Value::Array(transactions),
    };
    out.insert("transactions".into(), transactions);
    if !waiting.is_empty() {
        out.insert("waits_for_user".into(), Value::Array(waiting));
    }
    Value::Object(out)
}

/// Puts `since_last_call` (taken once) and `now` on an answer or refusal.
pub(in crate::agents) fn stamp(client: ClientId, result: &mut Res, t: &Target, cx: &mut App) {
    look(t, cx);
    let listed = match result {
        Ok(v) => v.get("app_state").is_some(),
        Err(e) => e.extra.as_ref().is_some_and(|x| x.get("app_state").is_some()),
    };
    let token = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client));
    let mut events = token.and_then(|token| cx.default_global::<News>().sessions.get_mut(&token).map(|s| std::mem::take(&mut s.events))).unwrap_or_default();
    events.sort_by_key(|e| (e.at, e.seq));
    let earlier = events.len().saturating_sub(LISTED);
    let since: Vec<Value> = events
        .iter()
        .skip(earlier)
        .map(said)
        .collect();
    let now = now(client, listed, t, cx);
    let fill = |out: &mut Map<String, Value>| {
        if !since.is_empty() {
            out.insert("since_last_call".into(), Value::Array(since.clone()));
            if earlier > 0 {
                out.insert("earlier_not_listed".into(), json!(earlier));
            }
        }
        if !now.is_null() {
            out.insert("now".into(), now.clone());
        }
    };
    match result {
        Ok(Value::Object(out)) => fill(out),
        Ok(_) => {}
        Err(e) => {
            let mut extra = match e.extra.take() {
                Some(Value::Object(o)) => o,
                _ => Map::new(),
            };
            fill(&mut extra);
            e.extra = Some(Value::Object(extra));
        }
    }
}
