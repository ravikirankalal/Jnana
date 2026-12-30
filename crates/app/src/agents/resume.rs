//! Phase 14j: an agent gets its session back. Its terminals are ordinary
//! tabs that came back with their connection (14l) and remember the agent
//! (`TerminalTab::last_agent`, with the session token); resuming re-tags
//! them as the agent's (the "not connected" strip goes) and answers what
//! came back:
//!
//! ```text
//! { session, terminals: [ { handle, title, connection, blocks, last_block,
//!   running, transaction, transaction_lost? } ], files, requests, notes }
//! ```

use chrono::{DateTime, Utc};
use gpui_kit::{App, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::{LastAgent, RolledBackWhen, TerminalTab};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::sessions::clock;
use super::{ClientId, Hub, Target};

/// A transaction a terminal lost while away: its rolled-back note
/// (`TerminalTab::rolled_back`, 14l), for its agent's next answer.
#[derive(Clone, Copy, Debug)]
struct Lost {
    when: RolledBackWhen,
    writes: usize,
    at: DateTime<Utc>,
}

/// The terminal's rolled-back note, timed: a quit at this run's start, a
/// closed connection now (it was reopened for the resume).
fn lost_of(tab: &TerminalTab) -> Option<Lost> {
    tab.rolled_back().map(|(when, writes)| {
        let at = match when {
            RolledBackWhen::JnanaQuit => super::started_at(),
            RolledBackWhen::ConnectionClosed | RolledBackWhen::Automatically(_) => Utc::now(),
        };
        Lost { when, writes, at }
    })
}

fn writes_word(n: usize) -> String {
    if n == 1 { "1 write".into() } else { format!("{n} writes") }
}

/// The note a lost transaction gives the agent, with its local time.
fn lost_note(lost: &Lost, handle: &str, connection: &str) -> String {
    let what = format!("the open transaction in {handle} ({}) was rolled back", writes_word(lost.writes));
    match lost.when {
        RolledBackWhen::JnanaQuit => format!("Jnana restarted at {}: {what}", clock(lost.at)),
        RolledBackWhen::ConnectionClosed => format!("{connection} was closed (reopened at {}): {what}", clock(lost.at)),
        RolledBackWhen::Automatically(cause) => format!("Jnana rolled it back by itself ({}): {what}", super::wait_tools::rollback_why(cause)),
    }
}

/// The terminals in the window that are session `token`'s: those it
/// opened, and reopened ones that remember it.
fn session_terminals(token: &str, ids: &[Uuid], t: &Target, cx: &App) -> Vec<Entity<TerminalTab>> {
    let Some(ws) = t.startup.read(cx).workspace() else { return Vec::new() };
    ws.read(cx)
        .terminal_tabs()
        .into_iter()
        .filter(|tab| {
            let t = tab.read(cx);
            ids.contains(&t.id()) || t.last_agent().is_some_and(|a| a.session.as_deref() == Some(token))
        })
        .collect()
}

/// Makes a reopened terminal agent `name`'s again (session `token`): the
/// agent's access on its connection, its strip connected (the "not
/// connected" strip goes), and it remembers the session.
pub fn retag(tab: &Entity<TerminalTab>, name: &str, token: &str, cx: &mut App) {
    let connection = tab.read(cx).connection();
    let agent = ConnectionRegistry::global(cx)
        .read(cx)
        .profile(connection)
        .cloned()
        .map(|p| AppPrefs::global(cx).prefs().agents.session_for(name, &p));
    let (who, session) = (name.to_string(), token.to_string());
    // Shown under its registered name when it has one (QA); `who` stays
    // the program's, the key the terminal remembers.
    let registered = Hub::try_global(cx).and_then(|h| h.read(cx).sessions().get(token).and_then(|s| s.identity.name.clone()));
    let shown = registered.clone().unwrap_or_else(|| who.clone());
    // Run 6: the live identity (its registered name) goes back on the tab
    // after `set_agent`, which clears it: the banner, the card and the
    // block headers then say "Qa21Bot", not the program.
    let identity = super::details::identity_of(token, cx);
    tab.update(cx, |t, cx| {
        if let Some(agent) = agent {
            t.set_agent(agent, cx);
        }
        // An agent's terminal carries its name in the strip and in every
        // answer ("RaviBot · Terminal"), from the moment it is taken.
        let title = agent_title(&shown, &t.jnana_title());
        t.set_title(title.into(), cx);
        t.set_agent_connected(true, cx);
        t.set_last_agent(Some(LastAgent { name: who, session: Some(session), display: registered }), cx);
        t.set_agent_identity(identity, cx);
    });
}

/// `title` with the agent `name` in front, as the strip numbers an agent's
/// terminal; a title that has it already is kept.
pub(crate) fn agent_title(name: &str, title: &str) -> String {
    let plain = title.split_once(" · ").map_or(title, |(_, rest)| rest);
    // QA pass 3 (17-60): an agent's terminal always has its number
    // ("RaviBot · Terminal 1"), as number_terminals titles it.
    let plain = if plain == "Terminal" { "Terminal 1" } else { plain };
    format!("{name} · {plain}")
}

/// Brings session `token` back to `client`: opens the connections whose
/// remembered tabs hold its terminals (14l), re-tags its terminals as the
/// agent's, and answers what came back.
pub(crate) fn answer(client: ClientId, token: &str, t: &Target, cx: &mut App) -> Value {
    let hub = Hub::global(cx);
    let Some(rec) = hub.read(cx).sessions().get(token).cloned() else {
        return json!({ "session": token, "terminals": [], "files": [], "requests": [], "notes": [] });
    };
    let name = hub.read(cx).client_name(client).unwrap_or_else(|| rec.name.clone());
    // Terminals still closed with their connection come back with it.
    if let Some(ws) = t.startup.read(cx).workspace() {
        let open: Vec<Uuid> = ws.read(cx).terminal_tabs().iter().map(|tab| tab.read(cx).id()).collect();
        let mut connections: Vec<Uuid> = rec
            .terminals
            .iter()
            .filter(|id| !open.contains(id))
            .filter_map(|id| ws.read(cx).remembered_connection_of_terminal(*id))
            .collect();
        connections.dedup();
        for connection in connections {
            let ws = ws.clone();
            _ = t.window.update(cx, |_, window, cx| ws.update(cx, |w, cx| w.open_connection_unasked(connection, window, cx)));
        }
    }
    let mut notes = Vec::new();
    let mut terminals = Vec::new();
    for tab in session_terminals(token, &rec.terminals, t, cx) {
        let (terminal, connection) = {
            let t = tab.read(cx);
            (t.id(), t.connection())
        };
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned();
        if !hub.read(cx).session_has_terminal(token, &tab) {
            retag(&tab, &name, token, cx);
        } else {
            tab.update(cx, |t, cx| t.set_agent_connected(true, cx));
        }
        hub.update(cx, |h, _| h.adopt_terminal(token, &tab, terminal));
        super::sync_holds(&tab, cx);
        let t = tab.read(cx);
        let lost = lost_of(t);
        // 14g: its short handle (the title when it has none).
        let handle = hub.read(cx).handle_in(token, super::handles::Kind::Terminal, tab.entity_id().as_u64()).unwrap_or_else(|| t.title().to_string());
        let connection_name = profile.as_ref().map(|p| p.display_name()).unwrap_or_default();
        if let Some(lost) = &lost {
            notes.push(lost_note(lost, &handle, &connection_name));
        }
        let last = t.blocks().last().map(|b| json!({ "name": b.name(), "sql": b.input, "status": if b.denied { "declined".to_string() } else { format!("{:?}", b.mark).to_lowercase() } }));
        let mut entry = json!({
            "handle": handle,
            "id": tab.entity_id().as_u64(),
            "title": t.title().to_string(),
            "connection": connection_name,
            "blocks": t.blocks().len(),
            "last_block": last,
            "running": t.is_running(),
            "transaction": super::tools::transaction_in(t, cx).unwrap_or_else(|| json!({ "open": false })),
        });
        if let Some(lost) = lost {
            entry["transaction_lost"] = json!({ "writes": lost.writes });
        }
        terminals.push(entry);
    }
    let mut files = Vec::new();
    if let Some(ws) = t.startup.read(cx).workspace() {
        let tabs = ws.read(cx).all_query_tabs();
        for path in &rec.files {
            match tabs.iter().find(|q| q.read(cx).file_path() == Some(path.as_path())).cloned() {
                Some(q) => {
                    hub.update(cx, |h, _| h.adopt_file(token, &q));
                    let f = q.read(cx);
                    let connection = f.connection(cx).and_then(|c| ConnectionRegistry::global(cx).read(cx).profile(c).map(|p| p.display_name()));
                    files.push(json!({ "handle": hub.read(cx).handle_in(token, super::handles::Kind::File, q.entity_id().as_u64()), "id": q.entity_id().as_u64(), "path": path.display().to_string(), "connection": connection, "unsaved": f.is_unsaved(cx) }));
                }
                None => files.push(json!({ "handle": null, "path": path.display().to_string(), "open": false })),
            }
        }
    }
    // 14b: the session's requests still open (pending, or done and not
    // collected).
    let requests = hub.read(cx).requests.of_session(token);
    // 17g: resume keeps the session's name (the user's rename included).
    let agent_name = hub.read(cx).sessions().get(token).and_then(|s| s.identity.name.clone());
    // 17b (decision 13): code runs that ended while it was away (stopped
    // because it left, or by Jnana's quit), each told once.
    let code_runs = super::code::told_on_resume(token, cx);
    for run in &code_runs {
        notes.push(format!(
            "Code run {} ended while you were away: {}.",
            run["run"].as_str().unwrap_or("?"),
            run["message"].as_str().unwrap_or("it stopped")
        ));
    }
    let mut out = json!({ "session": token, "name": agent_name, "terminals": terminals, "files": files, "requests": requests, "notes": notes });
    if !code_runs.is_empty() {
        out["code_runs"] = Value::Array(code_runs);
    }
    out
}

/// `list_tabs { resumable: true }`: the sessions of the same client name
/// and program that no socket holds, with their terminals and files.
pub(crate) fn resumable(client: ClientId, t: &Target, cx: &App) -> Value {
    let hub = Hub::global(cx).read(cx);
    let Some((name, path)) = hub.client_of(client) else { return json!([]) };
    let own = hub.session_token(client);
    let now = Utc::now();
    let list: Vec<Value> = hub
        .sessions()
        .resumable(&name, &path, own.as_deref(), now)
        .into_iter()
        .map(|s| {
            let open = session_terminals(&s.token, &s.terminals, t, cx);
            let terminals: Vec<Value> = s
                .terminals
                .iter()
                .map(|id| match open.iter().find(|tab| tab.read(cx).id() == *id) {
                    Some(tab) => {
                        let t = tab.read(cx);
                        let connection = ConnectionRegistry::global(cx).read(cx).profile(t.connection()).map(|p| p.display_name());
                        // As it will be once resumed: never a handle the
                        // agent already uses for another tab.
                        json!({ "handle": hub.handle_after_resume(client, &s.token, super::handles::Kind::Terminal, tab.entity_id().as_u64()), "id": tab.entity_id().as_u64(), "title": t.title().to_string(), "connection": connection, "blocks": t.blocks().len(), "open": true })
                    }
                    // Closed with its connection: it comes back on resume.
                    // Its connection, from the tabs Jnana remembers.
                    None => {
                        let connection = t
                            .startup
                            .read(cx)
                            .workspace()
                            .and_then(|ws| ws.read(cx).remembered_connection_of_terminal(*id))
                            // Else the one connection the session held (live
                            // MariaDB retest: connection null).
                            .or_else(|| (s.holds.len() == 1).then(|| s.holds[0].0))
                            .and_then(|c| ConnectionRegistry::global(cx).read(cx).profile(c).map(|p| p.display_name()));
                        let mut entry = json!({ "handle": null, "terminal": id.to_string(), "connection": connection, "open": false, "note": "closed with its connection; resume opens it again" });
                        if entry["connection"].is_null() {
                            entry["connection_note"] = json!("Jnana no longer knows which connection this terminal was on; resume tells you if it can't reopen it.");
                        }
                        entry
                    }
                })
                .collect();
            json!({
                "session": s.token,
                "last_seen": clock(s.last_seen),
                "terminals": terminals,
                "files": s.files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            })
        })
        .collect();
    Value::Array(list)
}

/// Sessions that expired: their reopened terminals stay the user's and no
/// longer offer Release (14i).
pub(crate) fn let_go(tokens: &[String], t: &Target, cx: &mut App) {
    let Some(ws) = t.startup.read(cx).workspace() else { return };
    for tab in ws.read(cx).terminal_tabs() {
        let theirs = tab.read(cx).last_agent().and_then(|a| a.session).is_some_and(|s| tokens.contains(&s));
        if theirs {
            tab.update(cx, |t, cx| t.set_agent_holds(false, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_terminal_has_the_same_title_in_every_answer() {
        assert_eq!(agent_title("Claude Code", "Terminal"), "Claude Code · Terminal 1");
        assert_eq!(agent_title("RaviBot", "Claude Code · Terminal"), "RaviBot · Terminal 1");
        assert_eq!(agent_title("Claude Code", "Claude Code · Terminal 2"), "Claude Code · Terminal 2");
        assert_eq!(agent_title("Codex", "Claude Code · Terminal 2"), "Codex · Terminal 2");
    }

    #[test]
    fn a_lost_transaction_reads_as_a_note_in_local_time() {
        let at = DateTime::parse_from_rfc3339("2026-12-08T11:19:00Z").unwrap().with_timezone(&Utc);
        let local = at.with_timezone(&chrono::Local).format("%H:%M %:z").to_string();
        let quit = Lost { when: RolledBackWhen::JnanaQuit, writes: 2, at };
        assert_eq!(lost_note(&quit, "t1", "Local Postgres"), format!("Jnana restarted at {local}: the open transaction in t1 (2 writes) was rolled back"));
        let closed = Lost { when: RolledBackWhen::ConnectionClosed, writes: 1, at };
        assert_eq!(
            lost_note(&closed, "t1", "Local Postgres"),
            format!("Local Postgres was closed (reopened at {local}): the open transaction in t1 (1 write) was rolled back")
        );
    }
}
