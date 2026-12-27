//! Which terminal a call uses: `open_terminal`'s choice (reuse, adopt one an
//! earlier session of the same client left, open a new one, or too many),
//! the terminals an agent may read and run in, and how they are found by
//! id, title or handle.
//!
//! Not here: opening one and waiting for it (`open.rs`), or what runs in it.

use gpui_kit::{App, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::workspace;
use crate::Workspace;
use crate::agents::errors::{AgentError, Code, bad_args, client_gone, err};
use crate::agents::{ClientId, Hub, Target};

/// What `open_terminal` does (14k).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    /// Gives back the session's terminal there.
    Reuse,
    /// Takes over one an earlier session of this client left there.
    Adopt,
    /// Opens a new one.
    Open,
    /// `new: true` past the cap.
    TooMany,
}

/// Reuse first, adopt before adding, more only on purpose (`new`), at most
/// `cap` of the session's own on one connection.
pub(super) fn pick_terminal(new: bool, mine: usize, cap: usize, can_adopt: bool) -> Pick {
    match (new, mine) {
        (true, n) if n >= cap => Pick::TooMany,
        (true, _) => Pick::Open,
        (false, 0) if can_adopt => Pick::Adopt,
        (false, 0) => Pick::Open,
        (false, _) => Pick::Reuse,
    }
}

/// Whether a terminal another session left may be adopted: the same
/// client name, nothing running, and its session gone or waiting to be
/// resumed (never one a connected agent has).
pub(super) fn may_adopt(same_name: bool, running: bool, left: Left) -> bool {
    same_name && !running && left != Left::Held
}

/// What became of the session a terminal was left by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Left {
    /// Expired, or never had one (before 14j).
    Gone,
    /// This client's, waiting within the grace; no socket holds it.
    Resumable,
    /// Another live session's.
    Held,
}

/// 14k: past the cap on `new: true`.
pub(in crate::agents) fn too_many_terminals(connection: &str, cap: usize, handles: &[String]) -> AgentError {
    let reuse = match handles {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    };
    err(Code::TooManyTerminals, format!("you have {cap} terminals on {connection}, as many as you may open"))
        .hint(format!("reuse {reuse}, or close_terminal one"))
}

/// 14k: a terminal on `connection` that client `client`'s earlier session
/// left there (same client name; its session expired, or is resumable and
/// not held by a connected agent), running nothing.
pub(super) fn adoptable(client: ClientId, connection: Uuid, ws: &Entity<Workspace>, cx: &App) -> Option<Entity<TerminalTab>> {
    ws.read(cx).terminals_of(connection).into_iter().rev().find(|tab| left_of(client, tab, cx).is_some_and(|(_, ok)| ok))
}

/// What became of the session terminal `tab` was left by, and whether
/// `client` may take it over (`None`: no agent ever ran there).
pub(super) fn left_of(client: ClientId, tab: &Entity<TerminalTab>, cx: &App) -> Option<(Left, bool)> {
    let hub = Hub::global(cx).read(cx);
    let (name, path) = hub.client_of(client)?;
    let own = hub.session_token(client);
    let now = chrono::Utc::now();
    let t = tab.read(cx);
    let last = t.last_agent()?;
    let left = match hub.live_session_of(tab).or(last.session) {
        None => Left::Gone,
        Some(token) if hub.sessions().get(&token).is_none_or(|s| s.expired(now)) => Left::Gone,
        Some(token) if hub.sessions().resumable(&name, &path, own.as_deref(), now).iter().any(|s| s.token == token) => Left::Resumable,
        Some(_) => Left::Held,
    };
    Some((left, may_adopt(last.name == name, t.is_running(), left)))
}

/// list_tabs { resumable: true }: the terminals of yours whose session
/// expired (not resumable), which open_terminal on their connection takes
/// over instead of opening a new one (live retest 4: resumable said [] and
/// open_terminal then took one over).
pub(in crate::agents) fn left_terminals(client: ClientId, t: &Target, cx: &App) -> Vec<Value> {
    let Some(ws) = t.startup.read(cx).workspace() else { return Vec::new() };
    ws.read(cx)
        .terminal_tabs()
        .into_iter()
        .filter(|tab| left_of(client, tab, cx).is_some_and(|(left, ok)| ok && left == Left::Gone))
        .map(|tab| {
            let r = tab.read(cx);
            let connection = ConnectionRegistry::global(cx).read(cx).profile(r.connection()).map(|p| p.display_name());
            json!({
                "id": tab.entity_id().as_u64(),
                "title": r.title().to_string(),
                "connection": connection,
                "blocks": r.blocks().len(),
                "note": "Yours from a session that ended: open_terminal on this connection takes it over (its blocks stay); pass new: true for a fresh one.",
            })
        })
        .collect()
}

/// One of the client's own terminals, by `terminal` (id or title, or 14g handle); the
/// latest it opened when absent.
pub(in crate::agents) fn own_terminal(client: ClientId, args: &Value, cx: &App) -> Result<Entity<TerminalTab>, AgentError> {
    let mine = Hub::global(cx).read(cx).terminals(client);
    if mine.is_empty() {
        return Err(no_terminal("you have no terminal open; call open_terminal first"));
    }
    match args.get("terminal") {
        None | Some(Value::Null) => Ok(mine.last().cloned().expect("not empty")),
        Some(v) => {
            let key = terminal_key(v)?;
            let by_handle = Hub::global(cx).read(cx).resolve_handle(client, crate::agents::handles::Kind::Terminal, &key);
            one_named(mine, &key, by_handle, cx)?.ok_or_else(|| no_terminal(format!("no terminal {key} of yours (the user may have closed it)")))
        }
    }
}

/// The one terminal of `tabs` that `key` names: by handle or id, else by
/// title. A name is the user's or an agent's to choose, so a title two of
/// them have names neither.
fn one_named(tabs: Vec<Entity<TerminalTab>>, key: &str, by_handle: Option<u64>, cx: &App) -> Result<Option<Entity<TerminalTab>>, AgentError> {
    if let Some(tab) = tabs.iter().find(|t| by_handle == Some(t.entity_id().as_u64()) || t.entity_id().as_u64().to_string() == key) {
        return Ok(Some(tab.clone()));
    }
    let named: Vec<_> = tabs.into_iter().filter(|t| t.read(cx).title().as_ref() == key).collect();
    if named.len() > 1 {
        return Err(bad_args("terminal", format!("{} terminals are called {key}: nothing was done", named.len())).hint("name it by its handle (t1) or id (list_tabs)"));
    }
    Ok(named.into_iter().next())
}

/// `no_terminal`, with where to look (acceptance: it had no hint).
pub(in crate::agents) fn no_terminal(message: impl Into<String>) -> AgentError {
    err(Code::NoTerminal, message).hint("see list_tabs for your terminals (t1, t2…)")
}

/// The `terminal` argument as the key a tab is found by: its id or title.
pub(super) fn terminal_key(v: &Value) -> Result<String, AgentError> {
    match v {
        Value::Number(n) => Ok(n.to_string()),
        Value::String(s) => Ok(s.trim().to_string()),
        other => Err(bad_args("terminal", format!("\"terminal\" must be an id or a title, not {other}"))),
    }
}

/// A terminal the agent may use: one of its own, or (by id or title) one
/// of the user's terminals (board AN: no agent mode).
pub(in crate::agents) fn readable_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<TerminalTab>, AgentError> {
    let key = match args.get("terminal") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.trim().to_string(),
        _ => return cx.update(|cx| own_terminal(client, args, cx)),
    };
    let ws = workspace(t, cx)?;
    cx.update(|cx| {
        // Its own and the user's together: a title in both names neither.
        let mut tabs = Hub::global(cx).read(cx).terminals(client);
        let users = ws.read(cx).shared_terminals(cx);
        let more: Vec<_> = users.into_iter().filter(|tab| !tabs.contains(tab)).collect();
        tabs.extend(more);
        let by_handle = Hub::global(cx).read(cx).resolve_handle(client, crate::agents::handles::Kind::Terminal, &key);
        one_named(tabs, &key, by_handle, cx)
    })?
    .ok_or_else(|| no_terminal(format!("no terminal {key}: see list_tabs for yours and the user's (the user may have closed it)")))
}

/// A terminal the agent may run in: its own, or (board AN5) any of the
/// user's, under the same rules: reads run, each write gets the write card
/// unless Always allow writes, Read-only refuses its writes. The second
/// value is the agent's name as a guest in the user's terminal (its blocks
/// carry it), `None` in its own.
pub(in crate::agents) fn runnable_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<(Entity<TerminalTab>, Option<String>), AgentError> {
    let tab = readable_terminal(client, args, t, cx)?;
    let mine = cx.update(|cx| Hub::global(cx).read(cx).terminals(client).contains(&tab));
    if mine {
        return Ok((tab, None));
    }
    let name = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).ok_or_else(client_gone)?;
    Ok((tab, Some(name)))
}
