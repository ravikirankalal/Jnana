//! Phase 14 (canvas "Allow and Always allow"): the user's Always allow
//! choices, made on a card, a Commit bar or strip, a chip, or Preferences ›
//! Agents. Each choice is stored (`jnana_db::AgentPrefs`), shown in
//! Activity ("You chose Always allow Claude Code’s edits on Staging
//! Postgres · 16:58", and a line when one is taken back), and told to the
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
        step: None,
        by: RunBy::You,
        title,
        reason: String::new(),
        tab: None,
        block: None,
        file: None,
        outcome: None,
        name: None,
        sql: None,
        tag: None,
        queries: Vec::new(),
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

/// What agent `agent` hasn't been told about its Always allow (taken once).
pub(super) fn take_notices(agent: &str, cx: &mut App) -> Vec<Value> {
    if cx.try_global::<Notices>().is_none_or(|n| !n.0.contains_key(agent)) {
        return Vec::new();
    }
    cx.default_global::<Notices>().0.remove(agent).unwrap_or_default()
}

/// What the agent is told: which kinds run without asking now.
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
    let line = if on { format!("You chose Always allow {what} on {name} · {}", clock()) } else { format!("You took back Always allow {what} on {name} · {}", clock()) };
    activity(connection, line, cx);
    let allowed = allowed_now(agent, connection, cx);
    let message = if on {
        format!("The user chose Always allow {what} on {name}: from now on your {} there run without asking{}. It covers only your own; the user can take it back at any time.", kind.word(), if matches!(kind, AllowKind::Commits) { "" } else { ", after a dry run" })
    } else {
        format!("The user took back Always allow {what} on {name}: your {} there ask again.", kind.word())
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
        format!("You took back “{label}” for {agent} on {name}: Jnana asks again · {}", clock())
    };
    activity(connection, line, cx);
    tell(agent, json!({ "connection": name, "question": label, "on": on, "message": if on { format!("Jnana no longer asks its question “{label}” for your {} on {name}.", q.kind().word()) } else { format!("Jnana asks its question “{label}” again on {name}.") } }), cx);
    true
}

/// Take back: every kind and question of `agent` on `connection`.
pub fn take_back_agent(agent: &str, connection: Uuid, cx: &mut App) {
    if AppPrefs::global(cx).prefs().agents.agent_allows(agent, connection).is_none() {
        return;
    }
    let a = agent.to_string();
    AppPrefs::update(cx, move |p| p.agents.take_back_all(&a, connection));
    let name = connection_name(connection, cx);
    activity(connection, format!("You took back every Always allow for {agent} on {name} · {}", clock()), cx);
    tell(agent, json!({ "connection": name, "allowed_now": [], "message": format!("The user took back every Always allow for you on {name}: your writes and commits there ask again.") }), cx);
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
    let line = if on { format!("You chose Always allow {label} on {name} · {}", clock()) } else { format!("You took back Always allow {label} on {name} · {}", clock()) };
    activity(connection, line, cx);
}

/// Take back every switch of yours on `connection`.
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
    jnana_terminal::TabAllowances { agent, your_commits: prefs.you_allowed(&profile, YourAllow::Commits).is_some() }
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
