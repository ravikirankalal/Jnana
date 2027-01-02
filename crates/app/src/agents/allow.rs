//! Phase 14 (canvas "Allow and Always allow"), board AC: the user's Always
//! allow for an agent's writes, made on a card, a chip, or Preferences ›
//! Agents. It is the agent's, Jnana-wide: one grant covers every
//! connection, Production included (a read-only connection still refuses
//! the write). Each choice is stored (`jnana_db::AgentPrefs`), shown in
//! Activity ("You chose Always allow Claude Code’s writes on every
//! connection · 16:58", and a line when one is revoked), and told to the
//! agent on its next answer (`always_allow_changed`). The user has no
//! Always allow of their own: Jnana never asks them Allow.

use std::collections::HashMap;

use gpui_kit::{App, Global};
use jnana_connections::ConnectionRegistry;
use jnana_db::AllowKind;
use jnana_terminal::RunBy;
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::access::{AgentAccess, access_of};
use crate::agent_steps::{AgentSteps, Entry};

/// What each agent (by client name) hasn't been told yet about its Always
/// allow, for its next answer (taken once).
#[derive(Default)]
struct Notices(HashMap<String, Vec<Value>>);
impl Global for Notices {}

fn now_stamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn clock() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

fn connection_name(connection: Uuid, cx: &App) -> String {
    ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_else(|| "this connection".into())
}

/// "Claude Code’s writes", "my commits".
pub fn owned_kind(agent: Option<&str>, kind: AllowKind) -> String {
    match agent {
        Some(a) => format!("{a}’s {}", kind.word()),
        None => format!("my {}", kind.word()),
    }
}

/// The Activity line for a choice of the user's.
fn activity(connection: Uuid, title: String, cx: &mut App) {
    let entry = Entry {
        by: RunBy::You,
        title,
        ..Entry::default()
    };
    AgentSteps::global(cx).update(cx, |s, cx| {
        s.push(connection, entry, cx);
    });
}

/// A real change only (callers return early when nothing changed), told
/// once, with when the user made it (`at`, local like the agents' times).
fn tell(agent: &str, mut notice: Value, cx: &mut App) {
    notice["at"] = json!(super::sessions::clock(chrono::Utc::now()));
    cx.default_global::<Notices>().0.entry(agent.to_string()).or_default().push(notice);
}

/// Each connection's agent access as last seen, to tell a change.
#[derive(Default)]
struct AccessSeen(HashMap<Uuid, AgentAccess>);
impl Global for AccessSeen {}

/// What each agent hasn't been told yet about access changes on the
/// connections it works on (`access_changed`, taken once).
#[derive(Default)]
struct AccessNotices(HashMap<String, Vec<Value>>);
impl Global for AccessNotices {}

fn access_meaning(a: AgentAccess) -> &'static str {
    match a {
        AgentAccess::ReadOnly => "you may only read there; writes are refused",
        AgentAccess::AskWrites => "each write there waits for the user's Allow, unless they always allow it",
    }
}

/// Follows the agents' access per connection, the same everywhere (16 Dec)
/// and changed only by the connection's Read only: a change is an Activity
/// line on the connection and, for each agent working there, an
/// `access_changed` notice on its next answer. Called from `agents::start`.
pub(super) fn watch_access(cx: &mut App) {
    let now = effective_access(cx);
    cx.default_global::<AccessSeen>().0 = now;
    cx.observe_global::<AppPrefs>(access_maybe_changed).detach();
    // A connection added or edited (its environment) can change it too.
    let registry = ConnectionRegistry::global(cx);
    cx.observe(&registry, |_, cx| access_maybe_changed(cx)).detach();
}

fn effective_access(cx: &App) -> HashMap<Uuid, AgentAccess> {
    ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| (p.id, access_of(p))).collect()
}

fn access_maybe_changed(cx: &mut App) {
    let now = effective_access(cx);
    let before = std::mem::take(&mut cx.default_global::<AccessSeen>().0);
    let changed: Vec<(Uuid, AgentAccess, AgentAccess)> =
        now.iter().filter_map(|(id, a)| before.get(id).filter(|b| *b != a).map(|b| (*id, *b, *a))).collect();
    cx.default_global::<AccessSeen>().0 = now;
    for (connection, was, is) in changed {
        // The agents' open terminals there take the new access: their
        // session reopens for it on the next run (`opened_for`), so a write
        // never runs with the access it had before (Phase 18 QA, bug 2).
        let terminals = super::Hub::try_global(cx).map(|h| h.read(cx).all_terminals_on(connection, cx)).unwrap_or_default();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned();
        for tab in terminals {
            let Some(agent) = tab.read(cx).agent_name().map(str::to_string) else { continue };
            let Some(session) = profile.as_ref().map(|p| AppPrefs::global(cx).prefs().agents.session_for(&agent, p)) else { continue };
            tab.update(cx, |t, cx| t.set_agent(session, cx));
        }
        let name = connection_name(connection, cx);
        let agents = super::Hub::try_global(cx).map(|h| h.read(cx).agents_on(connection, cx)).unwrap_or_default();
        // An Activity line where agents work (an environment's change in
        // Preferences touches every connection of it; only those matter).
        if !agents.is_empty() {
            activity(connection, format!("You changed agents’ access on {name} to {} · {}", is.label(), clock()), cx);
        }
        for agent in agents {
            let mut notice = json!({
                "connection": name,
                "was": was.word(),
                "access": is.word(),
                "message": format!("The user changed your access on {name} from {} to {}: {}.", was.word(), is.word(), access_meaning(is)),
            });
            notice["at"] = json!(super::sessions::clock(chrono::Utc::now()));
            cx.default_global::<AccessNotices>().0.entry(agent).or_default().push(notice);
        }
    }
}

/// What agent `agent` hasn't been told about its access (taken once).
pub(super) fn take_access_notices(agent: &str, cx: &mut App) -> Vec<Value> {
    if cx.try_global::<AccessNotices>().is_none_or(|n| !n.0.contains_key(agent)) {
        return Vec::new();
    }
    cx.default_global::<AccessNotices>().0.remove(agent).unwrap_or_default()
}

/// What agent `agent` hasn't been told about its Always allow (taken once).
pub(super) fn take_notices(agent: &str, cx: &mut App) -> Vec<Value> {
    if cx.try_global::<Notices>().is_none_or(|n| !n.0.contains_key(agent)) {
        return Vec::new();
    }
    cx.default_global::<Notices>().0.remove(agent).unwrap_or_default()
}

/// What the agent is told: which kinds run without asking now, for
/// list_connections (explore-pg trace: it had none): each kind on, with
/// since. Board AC: the agent's grant is Jnana-wide, the same on every
/// connection (a read-only connection still refuses its writes).
pub(super) fn always_allow_json(agent: &str, cx: &App) -> Value {
    let prefs = AppPrefs::global(cx).prefs();
    let on: Vec<Value> =
        AllowKind::ALL.into_iter().filter_map(|k| prefs.agents.allowed(agent, k).map(|since| json!({ "kind": k.word(), "since": since }))).collect();
    json!(on)
}

fn allowed_now(agent: &str, cx: &App) -> Vec<&'static str> {
    let prefs = AppPrefs::global(cx).prefs();
    AllowKind::ALL.into_iter().filter(|k| prefs.agents.allowed(agent, *k).is_some()).map(AllowKind::word).collect()
}

/// Where a choice about `agent` is said in Activity: the connection it was
/// made on (a card, a chip), else every connection the agent works on now
/// (Preferences).
fn said_on(agent: &str, at: Option<Uuid>, cx: &App) -> Vec<Uuid> {
    if let Some(at) = at {
        return vec![at];
    }
    let Some(hub) = super::Hub::try_global(cx) else { return Vec::new() };
    let hub = hub.read(cx);
    ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| p.id).filter(|id| hub.agents_on(*id, cx).iter().any(|a| a == agent)).collect()
}

/// Every agent terminal takes the grants as they are now (board AC: one
/// switch changes them on every connection at once).
pub fn sync_all(cx: &mut App) {
    let Some(hub) = super::Hub::try_global(cx) else { return };
    let ids: Vec<Uuid> = ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| p.id).collect();
    let tabs: Vec<_> = ids.into_iter().flat_map(|id| hub.read(cx).all_terminals_on(id, cx)).collect();
    for tab in tabs {
        sync_tab(&tab, cx);
    }
}

/// The user turns `agent`'s `kind` on or off, on every connection (board
/// AC). `at`: the connection it was chosen on (a card's Always allow, the
/// chip); `None` from Preferences.
pub fn set_agent_kind(agent: &str, at: Option<Uuid>, kind: AllowKind, on: bool, cx: &mut App) {
    let was = AppPrefs::global(cx).prefs().agents.allowed(agent, kind).is_some();
    if was == on {
        return;
    }
    let (a, now) = (agent.to_string(), now_stamp());
    AppPrefs::update(cx, move |p| p.agents.set_allowed(&a, kind, on, &now));
    let what = owned_kind(Some(agent), kind);
    // B2 (Run 7): the user's lines name it by its registered name (`agent`
    // is the program: the key the grant is kept under).
    let line = |connection: Uuid, cx: &App| {
        let shown = owned_kind(Some(&super::shown_name(Some(connection), agent, cx)), kind);
        if on {
            format!("You chose Always allow {shown} on every connection · {}", clock())
        } else {
            format!("You revoked Always allow {shown} on every connection · {}", clock())
        }
    };
    for connection in said_on(agent, at, cx) {
        let line = line(connection, cx);
        activity(connection, line, cx);
    }
    let allowed = allowed_now(agent, cx);
    let message = if on {
        format!(
            "The user chose Always allow {what}: from now on your {} run without asking on every connection (a read-only connection still refuses them). It covers only your own; the user can revoke it at any time.",
            kind.word()
        )
    } else {
        format!("The user revoked Always allow {what}: your {} ask again on every connection.", kind.word())
    };
    tell(agent, json!({ "kind": kind.word(), "on": on, "allowed_now": allowed, "message": message }), cx);
    sync_all(cx);
}

/// A card's "Always allow writes and commits": the writes, and from now on
/// its commits over the user's changes too (#282). Only a menu that says so
/// gives this.
pub fn allow_writes_and_commits(agent: &str, at: Option<Uuid>, cx: &mut App) {
    set_agent_kind(agent, at, AllowKind::Writes, true, cx);
    let (a, now) = (agent.to_string(), now_stamp());
    AppPrefs::update(cx, move |p| p.agents.allow_writes_and_commits(&a, &now));
}

/// Revoke: everything `agent` is always allowed, on every connection. `at`:
/// the connection it was chosen on (the chip); `None` from Preferences.
pub fn take_back_agent(agent: &str, at: Option<Uuid>, cx: &mut App) {
    if AppPrefs::global(cx).prefs().agents.agent_allows(agent).is_none() {
        return;
    }
    let a = agent.to_string();
    AppPrefs::update(cx, move |p| p.agents.take_back_all(&a));
    let line = format!("You revoked every Always allow for {agent} · {}", clock());
    for connection in said_on(agent, at, cx) {
        activity(connection, line.clone(), cx);
    }
    tell(
        agent,
        json!({ "allowed_now": [], "message": "The user revoked every Always allow for you: your writes ask again on every connection (a write you're allowed carries its commit)." }),
        cx,
    );
    sync_all(cx);
}

/// What terminal `tab`'s agent runs without asking now: its kinds, the
/// same on every connection (board AC). Jnana's safety questions never ask
/// on an agent's statement (the user, 16 Dec, item 3), so nothing is
/// "covered". The user's own commits have no Always allow: they commit.
pub fn tab_allowances(tab: &gpui_kit::Entity<jnana_terminal::TerminalTab>, cx: &App) -> jnana_terminal::TabAllowances {
    let t = tab.read(cx);
    let prefs = &AppPrefs::global(cx).prefs().agents;
    let name = t.agent_name().map(str::to_string).or_else(|| t.last_agent().map(|a| a.name));
    let agent = name.and_then(|name| {
        let kinds: Vec<(AllowKind, String)> =
            AllowKind::ALL.into_iter().filter_map(|k| prefs.allowed(&name, k).map(|s| (k, crate::agents::tools::since_clock(s)))).collect();
        (!kinds.is_empty()).then_some(jnana_terminal::AgentAllowance { name, kinds })
    });
    jnana_terminal::TabAllowances { agent }
}

/// `mark` with who `client` is (its session token, the same over a
/// reconnect) and the user's standing word on commits (#282), unless it
/// carries the word of a card already.
pub(super) fn named_mark(mut mark: jnana_terminal::RunMark, client: super::ClientId, cx: &App) -> jnana_terminal::RunMark {
    let Some(hub) = super::Hub::try_global(cx) else { return mark };
    let hub = hub.read(cx);
    mark.session = hub.session_token(client);
    let covers = hub.client_name(client).is_some_and(|name| AppPrefs::global(cx).prefs().agents.covers_commits(&name));
    mark.word = mark.word.or(covers.then_some(jnana_db::Word::Always));
    mark
}

/// Keeps `tab`'s allowances current (its chip).
pub fn sync_tab(tab: &gpui_kit::Entity<jnana_terminal::TerminalTab>, cx: &mut App) {
    let a = tab_allowances(tab, cx);
    tab.update(cx, |t, cx| t.set_allowances(a, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_carry_the_owner() {
        assert_eq!(owned_kind(Some("Claude Code"), AllowKind::Writes), "Claude Code’s writes");
        assert_eq!(owned_kind(None, AllowKind::Writes), "my writes");
    }
}
