//! The agents service: starts with the window, follows the Preferences
//! switch (listen / stop), and runs each queued job on the UI thread (a
//! hello, a tool call with its notes, a client's leave).
//!
//! Not here: the socket threads that queue the jobs (socket.rs), the hub
//! they act on (hub_clients.rs), the tools (tools.rs).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity};
use jnana_ui::AppPrefs;
use serde_json::Value;

use super::hello::hello;
use super::labels::StartupRef;
use super::socket::{Job, bind, listen, reply_line, unbind};
use super::{GlobalHub, Hub, Target, allow, catalog_tools, code, details, errors, held_commits, identity, prompts, reconnect, release, resume, session_state, sessions, started_at, tools, wait_tools};
use crate::Startup;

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
    session_state::news::start(&target, cx);
    // 14a: how each transaction ended, for wait_transaction.
    {
        let t = target.clone();
        let registry = jnana_connections::ConnectionRegistry::global(cx);
        cx.subscribe(&registry, move |_, event: &jnana_connections::RegistryEvent, cx| {
            wait_tools::on_registry(event, &t, cx);
            held_commits::on_registry(event, cx);
            reconnect::on_registry(event, cx);
        })
        .detach();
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
                        let mut was_resumed = false;
                        if let Ok(Value::Object(out)) = &mut result
                            && let Some(resumed) = cx.update(|cx| Hub::try_global(cx).and_then(|h| h.update(cx, |h, _| h.take_resumed(client))))
                        {
                            was_resumed = true;
                            out.insert("resumed".into(), resumed);
                        }
                        // The first answer of a connected session (so after
                        // every reconnect too) says where things stand,
                        // refusals included.
                        let tell = known && !unnamed && cx.update(|cx| Hub::try_global(cx).is_some_and(|h| h.update(cx, |h, _| h.first_answer(client))));
                        if tell {
                            cx.update(|cx| session_state::put_app_state(client, was_resumed, &mut result, &target, cx));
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
                                // Said once more by later answers while the
                                // next write is still to be refused for it.
                                token.map(|tk| Some(wait_tools::take_lost(&tk, cx)).filter(|l| !l.is_empty()).unwrap_or_else(|| super::unsaved::carried(&tk, cx))).unwrap_or_default()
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
                        // Where things stand now, and what happened since
                        // this session's previous answer: on every answer
                        // and refusal, read as it leaves.
                        if known && !catalog_tools::RESOURCE_CALLS.contains(&tool.as_str()) {
                            cx.update(|cx| session_state::news::stamp(client, &mut result, &target, cx));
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

/// Phase 15c (decision 10): holds kept on a merged-away connection move to
/// the kept one, now and after each merge.
pub(super) fn follow_profile_merges(hub: &Entity<Hub>, cx: &mut App) {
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
