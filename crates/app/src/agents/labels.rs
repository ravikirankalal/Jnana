//! How the user knows each agent: the registered name a session shows
//! under (17g), choosing it, and renaming it.
//!
//! Not here: the names of the queries an agent writes (names.rs), the
//! session's identity rules (identity.rs), the agent details view
//! (details.rs).

use gpui_kit::{App, Entity, WeakEntity};
use jnana_terminal::TerminalTab;
use serde_json::Value;

use super::errors::{self, AgentError};
use super::{ClientId, Hub, Startup, code, details, identity, resume, sessions};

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
                let title = resume::agent_title(&shown, &t.jnana_title());
                t.set_title(title.into(), cx);
            });
        }
    }
    cx.refresh_windows();
    Ok(())
}

/// The window's workspace, for what the hub has no handle to.
pub(super) struct StartupRef(pub(super) Entity<Startup>);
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
