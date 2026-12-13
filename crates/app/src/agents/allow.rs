//! Phase 14 (canvas "Allow and Always allow"): the user's Always allow
//! choices, made on a card, a Commit bar or strip, a chip, or Preferences ›
//! Agents. Each choice is stored (`jnana_db::AgentPrefs`), shown in
//! Activity ("You chose Always allow Claude Code’s edits on Staging
//! Postgres · 16:58", and a line when one is revoked), and told to the
//! agent on its next answer (`always_allow_changed`). Never on Production:
//! the stored checks say no there whatever is set.

use std::collections::HashMap;

use gpui_kit::{App, Global};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AllowKind, CoveredQuestion, YourAllow};
use jnana_terminal::RunBy;
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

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

/// "Claude Code’s edits", "my commits".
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
/// once, with when the user made it (`at`, IST like the agents' times).
fn tell(agent: &str, mut notice: Value, cx: &mut App) {
    notice["at"] = json!(super::sessions::ist(chrono::Utc::now()));
    cx.default_global::<Notices>().0.entry(agent.to_string()).or_default().push(notice);
}

/// Each connection's agent access as last seen, to tell a change.
#[derive(Default)]
struct AccessSeen(HashMap<Uuid, jnana_db::AgentAccess>);
impl Global for AccessSeen {}

/// What each agent hasn't been told yet about access changes on the
/// connections it works on (`access_changed`, taken once).
#[derive(Default)]
struct AccessNotices(HashMap<String, Vec<Value>>);
impl Global for AccessNotices {}

fn access_word(a: jnana_db::AgentAccess) -> &'static str {
    match a {
        jnana_db::AgentAccess::None => "none",
        jnana_db::AgentAccess::ReadOnly => "read_only",
        jnana_db::AgentAccess::AskWrites => "ask_writes",
        jnana_db::AgentAccess::ReadWrite => "read_write",
    }
}

fn access_meaning(a: jnana_db::AgentAccess) -> &'static str {
    match a {
        jnana_db::AgentAccess::None => "the connection is no longer shown to you, and nothing runs there",
        jnana_db::AgentAccess::ReadOnly => "you may only read there; writes are refused",
        jnana_db::AgentAccess::AskWrites => "each write there waits for the user's Allow",
        jnana_db::AgentAccess::ReadWrite => "writes there run without asking",
    }
}

/// Follows the agents' access per connection (the connection dialog's
/// Agents, Preferences › Agents' environments): a change is an Activity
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

fn effective_access(cx: &App) -> HashMap<Uuid, jnana_db::AgentAccess> {
    let prefs = &AppPrefs::global(cx).prefs().agents;
    ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| (p.id, prefs.access_to(p))).collect()
}

fn access_maybe_changed(cx: &mut App) {
    let now = effective_access(cx);
    let before = std::mem::take(&mut cx.default_global::<AccessSeen>().0);
    let changed: Vec<(Uuid, jnana_db::AgentAccess, jnana_db::AgentAccess)> =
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
            let Some(session) = profile.as_ref().and_then(|p| AppPrefs::global(cx).prefs().agents.session_for(&agent, p)) else { continue };
            tab.update(cx, |t, cx| t.set_agent(session, cx));
        }
        let name = connection_name(connection, cx);
        let agents = super::Hub::try_global(cx).map(|h| h.read(cx).agents_on(connection, cx)).unwrap_or_default();
        // An Activity line where agents work (an environment's change in
        // Preferences touches every connection of it; only those matter).
        if !agents.is_empty() {
            activity(connection, format!("You changed agents’ access on {name} to {} · {}", access_label(is), clock()), cx);
        }
        for agent in agents {
            let mut notice = json!({
                "connection": name,
                "was": access_word(was),
                "access": access_word(is),
                "message": format!("The user changed your access on {name} from {} to {}: {}.", access_word(was), access_word(is), access_meaning(is)),
            });
            notice["at"] = json!(super::sessions::ist(chrono::Utc::now()));
            cx.default_global::<AccessNotices>().0.entry(agent).or_default().push(notice);
        }
    }
}

fn access_label(a: jnana_db::AgentAccess) -> &'static str {
    match a {
        jnana_db::AgentAccess::None => "No access",
        jnana_db::AgentAccess::ReadOnly => "Read only",
        jnana_db::AgentAccess::AskWrites => "Ask before writes",
        jnana_db::AgentAccess::ReadWrite => "Read and write",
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

/// What the agent is told: which kinds run without asking now.
/// `agent`'s Always allow on `profile`, for list_connections (explore-pg
/// trace: it had none): each kind on, with since.
pub(super) fn always_allow_json(agent: &str, profile: &jnana_db::ConnectionProfile, cx: &App) -> Value {
    let prefs = AppPrefs::global(cx).prefs();
    let on: Vec<Value> = AllowKind::ALL
        .into_iter()
        .filter_map(|k| prefs.agents.allowed(agent, profile, k).map(|since| json!({ "kind": k.word(), "since": since })))
        .collect();
    json!(on)
}

fn allowed_now(agent: &str, connection: Uuid, cx: &App) -> Vec<&'static str> {
    let prefs = AppPrefs::global(cx).prefs();
    let Some(profile) = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned() else { return Vec::new() };
    AllowKind::ALL.into_iter().filter(|k| prefs.agents.allowed(agent, &profile, *k).is_some()).map(AllowKind::word).collect()
}

/// The user turns `agent`'s `kind` on `connection` on or off (a card's
/// Always allow, the chip, Preferences).
pub fn set_agent_kind(agent: &str, connection: Uuid, kind: AllowKind, on: bool, cx: &mut App) {
    let was = AppPrefs::global(cx).prefs().agents.agent_allows(agent, connection).is_some_and(|a| a.kinds.contains_key(&kind));
    if was == on {
        return;
    }
    let (a, now) = (agent.to_string(), now_stamp());
    AppPrefs::update(cx, move |p| p.agents.set_allowed(&a, connection, kind, on, &now));
    let name = connection_name(connection, cx);
    let what = owned_kind(Some(agent), kind);
    let line = if on { format!("You chose Always allow {what} on {name} · {}", clock()) } else { format!("You revoked Always allow {what} on {name} · {}", clock()) };
    activity(connection, line, cx);
    let allowed = allowed_now(agent, connection, cx);
    let message = if on {
        format!("The user chose Always allow {what} on {name}: from now on your {} there run without asking. It covers only your own; the user can revoke it at any time.", kind.word())
    } else {
        format!("The user revoked Always allow {what} on {name}: your {} there ask again.", kind.word())
    };
    tell(agent, json!({ "connection": name, "kind": kind.word(), "on": on, "allowed_now": allowed, "message": message }), cx);
}

/// One of Jnana's questions covered by `agent`'s kind (Preferences only).
/// False when its kind is off (the switch needs it).
pub fn set_agent_question(agent: &str, connection: Uuid, q: CoveredQuestion, on: bool, cx: &mut App) -> bool {
    let kind_on = AppPrefs::global(cx).prefs().agents.agent_allows(agent, connection).is_some_and(|a| a.kinds.contains_key(&q.kind()));
    if on && !kind_on {
        return false;
    }
    let (a, now) = (agent.to_string(), now_stamp());
    AppPrefs::update(cx, move |p| {
        p.agents.set_question(&a, connection, q, on, &now);
    });
    let name = connection_name(connection, cx);
    let label = question_label(q);
    let line = if on {
        format!("You chose to let {agent}’s {} cover “{label}” on {name} · {}", q.kind().word(), clock())
    } else {
        format!("You revoked “{label}” for {agent} on {name}: Jnana asks again · {}", clock())
    };
    activity(connection, line, cx);
    tell(agent, json!({ "connection": name, "question": label, "on": on, "message": if on { format!("Jnana no longer asks its question “{label}” for your {} on {name}.", q.kind().word()) } else { format!("Jnana asks its question “{label}” again on {name}.") } }), cx);
    true
}

/// Revoke: every kind and question of `agent` on `connection`.
pub fn take_back_agent(agent: &str, connection: Uuid, cx: &mut App) {
    if AppPrefs::global(cx).prefs().agents.agent_allows(agent, connection).is_none() {
        return;
    }
    let a = agent.to_string();
    AppPrefs::update(cx, move |p| p.agents.take_back_all(&a, connection));
    let name = connection_name(connection, cx);
    activity(connection, format!("You revoked every Always allow for {agent} on {name} · {}", clock()), cx);
    tell(agent, json!({ "connection": name, "allowed_now": [], "message": format!("The user revoked every Always allow for you on {name}: your writes and commits there ask again.") }), cx);
}

/// The user's own switch `what` on `connection`.
pub fn set_yours(connection: Uuid, what: YourAllow, on: bool, cx: &mut App) {
    let was = AppPrefs::global(cx).prefs().agents.your_allow.get(&connection).is_some_and(|m| m.contains_key(&what));
    if was == on {
        return;
    }
    let now = now_stamp();
    AppPrefs::update(cx, move |p| p.agents.set_you_allowed(connection, what, on, &now));
    let name = connection_name(connection, cx);
    let label = yours_label(what);
    let line = if on { format!("You chose Always allow {label} on {name} · {}", clock()) } else { format!("You revoked Always allow {label} on {name} · {}", clock()) };
    activity(connection, line, cx);
}

/// Revoke every switch of yours on `connection`.
pub fn take_back_yours(connection: Uuid, cx: &mut App) {
    let on: Vec<YourAllow> = AppPrefs::global(cx).prefs().agents.your_allow.get(&connection).map(|m| m.keys().copied().collect()).unwrap_or_default();
    for what in on {
        set_yours(connection, what, false, cx);
    }
}

/// What terminal `tab` runs without asking now: its agent's kinds and
/// covered questions on its connection, and your commits (empty on
/// Production: the stored checks say no there).
pub fn tab_allowances(tab: &gpui_kit::Entity<jnana_terminal::TerminalTab>, cx: &App) -> jnana_terminal::TabAllowances {
    let t = tab.read(cx);
    let Some(profile) = ConnectionRegistry::global(cx).read(cx).profile(t.connection()).cloned() else { return Default::default() };
    let prefs = &AppPrefs::global(cx).prefs().agents;
    let name = t.agent_name().map(str::to_string).or_else(|| t.last_agent().map(|a| a.name));
    let agent = name.and_then(|name| {
        let kinds: Vec<(AllowKind, String)> =
            AllowKind::ALL.into_iter().filter_map(|k| prefs.allowed(&name, &profile, k).map(|s| (k, crate::agents::tools::since_clock(s)))).collect();
        let covered: Vec<CoveredQuestion> = CoveredQuestion::ALL.into_iter().filter(|q| prefs.covers(&name, &profile, *q)).collect();
        (!kinds.is_empty()).then_some(jnana_terminal::AgentAllowance { name, kinds, covered })
    });
    // 13 Dec (the user's call): the terminal no longer has "Always allow my
    // commits"; its prompt's Autocommit checkbox (Confirm commits off) is
    // the one switch for your commits. The SQL editor still reads it.
    jnana_terminal::TabAllowances { agent, your_commits: false }
}

/// Keeps `tab`'s allowances current (its chips, its automatic commits,
/// the questions its agent's switches cover).
pub fn sync_tab(tab: &gpui_kit::Entity<jnana_terminal::TerminalTab>, cx: &mut App) {
    let a = tab_allowances(tab, cx);
    tab.update(cx, |t, cx| t.set_allowances(a, cx));
}

/// "my commits", "statements that commit by themselves", …
pub fn yours_label(what: YourAllow) -> &'static str {
    match what {
        YourAllow::Commits => "my commits",
        YourAllow::ImplicitCommits => "statements that commit by themselves",
        YourAllow::EveryRowWrites => "UPDATE or DELETE on every row",
        YourAllow::Drop => "DROP",
    }
}

/// The question as Preferences names it.
pub fn question_label(q: CoveredQuestion) -> &'static str {
    match q {
        CoveredQuestion::EveryRowEdit => "UPDATE or MERGE on every row",
        CoveredQuestion::EveryRowDelete => "DELETE on every row, TRUNCATE",
        CoveredQuestion::Drop => "DROP (Run anyway)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_carry_the_owner() {
        assert_eq!(owned_kind(Some("Claude Code"), AllowKind::Edits), "Claude Code’s edits");
        assert_eq!(owned_kind(None, AllowKind::Commits), "my commits");
        assert_eq!(yours_label(YourAllow::ImplicitCommits), "statements that commit by themselves");
        assert_eq!(question_label(CoveredQuestion::Drop), "DROP (Run anyway)");
    }
}
