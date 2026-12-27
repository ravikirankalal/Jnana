//! An agent's details wherever its name shows (17g, decision 34): the
//! facts of its session for AgentDetails, Rename… (decision 35), and the
//! identity the agent's terminals draw (17i).

use std::collections::HashMap;

use chrono::Local;
use gpui_kit::{App, SharedString};
use jnana_connections::ConnectionRegistry;
use jnana_ui::AgentDetails;

use super::Hub;
use super::sessions::SessionRec;

/// Rename… while it is open: per agent name, whether the field shows and
/// the message under it.
#[derive(Default)]
struct Renaming(HashMap<String, (bool, Option<String>)>);
impl gpui_kit::Global for Renaming {}

/// Registers the details source for every crate that draws a name.
pub(crate) fn start(cx: &mut App) {
    jnana_ui::set_agent_details_source(cx, details);
}

/// The session called `name` (live, or held in its grace), by its label.
fn session_named<'a>(hub: &'a Hub, name: &str) -> Option<&'a SessionRec> {
    let all = hub.sessions().all();
    all.iter().filter(|s| s.label().eq_ignore_ascii_case(name)).max_by_key(|s| s.held_by.is_some())
}

/// "shop-dev since 15:02, orders since 15:10".
fn holds_words(s: &SessionRec, cx: &App) -> Option<String> {
    if s.holds.is_empty() {
        return None;
    }
    let registry = ConnectionRegistry::global(cx).read(cx);
    Some(
        s.holds
            .iter()
            .map(|(c, since)| {
                let name = registry.profile(*c).map(|p| p.display_name()).unwrap_or_else(|| c.to_string());
                format!("{name} since {}", since.with_timezone(&Local).format("%H:%M"))
            })
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// AgentDetails for the agent called `name`: its facts while Jnana knows
/// its session, the name alone otherwise; Rename… is wired to the session.
fn details(id: SharedString, name: &str, cx: &App) -> AgentDetails {
    let mut d = AgentDetails::new(id, SharedString::from(name.to_string()));
    let Some(hub) = Hub::try_global(cx) else { return d };
    let hub = hub.read(cx);
    let Some(s) = session_named(hub, name) else { return d };
    d = d.program(s.name.clone(), s.path.clone()).folder(s.identity.folder.as_ref().map(|f| f.display().to_string())).purpose(s.identity.purpose.clone()).session(s.token.clone());
    if let Some(started) = s.identity.started {
        d = d.started(started.with_timezone(&Local));
    }
    if let Some(holds) = holds_words(s, cx) {
        d = d.holds(holds);
    }
    let (renaming, error) = cx.try_global::<Renaming>().and_then(|r| r.0.get(name).cloned()).unwrap_or_default();
    let key = name.to_string();
    let token = s.token.clone();
    d.renaming(renaming)
        .rename_error(error)
        .on_renaming({
            let key = key.clone();
            move |on, _, cx| {
                cx.default_global::<Renaming>().0.insert(key.clone(), (on, None));
                cx.refresh_windows();
            }
        })
        .on_rename(move |new, _, cx| {
            match super::rename_agent(&token, new.as_ref(), cx) {
                Ok(()) => {
                    cx.default_global::<Renaming>().0.remove(&key);
                }
                Err(e) => {
                    cx.default_global::<Renaming>().0.insert(key.clone(), (true, Some(e)));
                }
            }
            cx.refresh_windows();
        })
}

/// The identity session `token`'s terminals draw (17i): its name, program,
/// folder, purpose, start and holds; `None` before it registered.
pub(crate) fn identity_of(token: &str, cx: &App) -> Option<jnana_terminal::AgentIdentity> {
    let hub = Hub::try_global(cx)?;
    let hub = hub.read(cx);
    let s = hub.sessions().all().iter().find(|s| s.token == token)?;
    let name = s.identity.name.clone()?;
    Some(jnana_terminal::AgentIdentity {
        name: name.into(),
        program: s.name.clone(),
        path: s.path.clone(),
        folder: s.identity.folder.as_ref().map(|f| f.display().to_string()),
        purpose: s.identity.purpose.clone(),
        started: s.identity.started.map(|t| t.with_timezone(&Local)),
        session: Some(s.token.clone()),
        holds: holds_words(s, cx),
    })
}

/// Pushes session `token`'s identity to its terminals (after register, a
/// rename, a hold that changed, a terminal that joined it).
pub(crate) fn push_identity(token: &str, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let identity = identity_of(token, cx);
    let terminals = hub.read(cx).session_terminals(token);
    for tab in terminals {
        let identity = identity.clone();
        tab.update(cx, |t, cx| {
            // QA: the strip's title names the agent as the user knows it
            // ("RaviBot · Terminal 2"), not its program.
            if let Some(name) = identity.as_ref().map(|i| i.name.to_string()).filter(|n| !n.is_empty()) {
                let title = super::resume::agent_title(&name, &t.jnana_title());
                t.set_title(title.into(), cx);
            }
            t.set_agent_identity(identity, cx)
        });
    }
}
