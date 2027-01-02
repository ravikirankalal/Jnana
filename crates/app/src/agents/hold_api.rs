//! The free functions the rest of the app calls about holds (one agent per
//! connection, 14i): who holds a connection, may a client work on it,
//! release, and what closing a tab does to a hold.
//!
//! Not here: the hold state itself (hub_holds.rs), the sessions (sessions.rs),
//! the release flow's data (release.rs).

use gpui_kit::{App, Entity};
use jnana_terminal::TerminalTab;

use super::errors::AgentError;
use super::{ClientId, Hub, allow, sessions};

/// The user released `connection` (the strip's Release or the Agent
/// page's, 14i): no agent holds it, and the holder's terminals there are
/// the user's.
pub fn release(connection: uuid::Uuid, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| h.release_connection(connection, cx));
}

/// Canvas agent-status: who holds `connection` and what (the hold line).
pub(crate) fn hold_of(connection: uuid::Uuid, cx: &App) -> Option<super::release::Hold> {
    Hub::try_global(cx)?.read(cx).hold_of(connection, cx)
}

/// Release: the holder's files on `connection` leave its session.
pub(crate) fn release_files_of(token: &str, connection: uuid::Uuid, cx: &mut App) -> Vec<Entity<jnana_query::QueryTab>> {
    let Some(hub) = Hub::try_global(cx) else { return Vec::new() };
    hub.update(cx, |h, cx| h.release_files_of(token, connection, cx))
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
                agent_name: Some(who.clone()).filter(|w| !w.is_empty()),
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
    super::tab_return::remember(client, file, cx);
    Ok(())
}

/// What a refused agent's line says (canvas agent activity, Spec (d)), the
/// time local. `left`: when a holder that left did, and when
/// its hold frees.
pub(super) fn busy_line(
    who: &str,
    holder: &str,
    connection: &str,
    since: chrono::DateTime<chrono::Utc>,
    left: Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>,
) -> String {
    if let Some((at, frees)) = left {
        return format!(
            "A {holder} session that left at {} still holds {connection} (it frees at {}), so nothing {who} asked ran here.",
            sessions::clock(at),
            sessions::clock(frees)
        );
    }
    let at = sessions::clock(since);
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
