//! `open_terminal`: a terminal of the agent's own on a connection, and the
//! wait for its session to open. Reuses, adopts or opens (`terminals.rs`
//! chooses), then answers with what the terminal is and whether it is
//! connected.
//!
//! Not here: which terminal to pick (`terminals.rs`), or running anything
//! in it (`run_stages.rs`, `tools.rs`).

use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_db::ConnectionProfile;
use jnana_terminal::TerminalTab;
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use super::{
    OPEN_TERMINAL_WAIT, Pick, Res, TERMINAL_CONNECT, adoptable, connection_status, engine_word, linked, mark_taken, pick_terminal, prompt_shown,
    reopens_message, resolve_connection, show_tab, sleep, str_arg, tab_block_json, too_many_terminals, with_keychain_wait, with_open_wait, workspace,
};
use super::block_rows::attach_rows;
use crate::agents::access::AgentAccess;
use crate::agents::errors::{Code,bad_args, client_gone, err, window_gone};
use crate::agents::{ClientId, Hub, Target};

/// `open_terminal`: a terminal of the agent's own on any connection (board
/// AN: no agent mode; allowing the agent once is the permission).
pub(in crate::agents) async fn open_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let mut out = open_terminal_inner(client, args, t, cx).await?;
    // An autocommit asked for is answered, never ignored.
    if args.get("autocommit").is_some_and(|v| !v.is_null()) {
        out["autocommit_refused"] = json!({ "code": "not_offered", "message": crate::agents::tools::NO_AUTOCOMMIT });
    }
    Ok(out)
}

async fn open_terminal_inner(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let arg = str_arg(args, "connection").ok_or_else(|| bad_args("connection", "\"connection\" is required: its name or id from list_connections"))?.to_string();
    let ws = workspace(t, cx)?;
    let (profile, access) = cx.update(|cx| resolve_connection(&arg, cx))?;
    let name = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).ok_or_else(client_gone)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    // 14i: one agent per connection.
    cx.update(|cx| crate::agents::check_hold(client, profile.id, cx))?;
    // Its password, or a secret its SSH host refused, is the person's to
    // give: nothing is opened, sent or asked for an agent.
    if cx.update(|cx| jnana_connections::password_prompt::waits_for_the_user(profile.id, cx)) {
        return Err(crate::agents::asks::needs_error(
            "password",
            format!("{} waits for the user: they connect it in Jnana. Nothing was sent.", profile.name),
        ));
    }
    // How long to wait for the connection to open.
    let wait_ms = args.get("wait_ms").and_then(Value::as_u64);
    // The terminal's session opens with the agent's access as it is now.
    let agent = cx.update(|cx| AppPrefs::global(cx).prefs().agents.session_for(&name, &profile));
    let open_wait = wait_ms.map_or(OPEN_TERMINAL_WAIT, Duration::from_millis);
    let new = args.get("new").and_then(Value::as_bool).unwrap_or(false);
    let focus = args.get("focus").and_then(Value::as_bool).unwrap_or(false);
    // 14k: reuse first, adopt before adding, more only on purpose.
    let mine = cx.update(|cx| Hub::global(cx).read(cx).session_terminals_on(client, profile.id, cx));
    let cap = usize::from(cx.update(|cx| AppPrefs::global(cx).prefs().agents.terminals_per_connection()));
    let adopt = if !new && mine.is_empty() { cx.update(|cx| adoptable(client, profile.id, &ws, cx)) } else { None };
    let pick = pick_terminal(new, mine.len(), cap, adopt.is_some());
    if pick == Pick::TooMany {
        let handles: Vec<String> = cx.update(|cx| {
            let hub = Hub::global(cx).read(cx);
            mine.iter().map(|t| hub.handle_of(client, crate::agents::handles::Kind::Terminal, t.entity_id().as_u64()).unwrap_or_else(|| t.read(cx).title().to_string())).collect()
        });
        return Err(too_many_terminals(&profile.name, cap, &handles));
    } else if pick == Pick::Reuse
        && let Some(tab) = mine.last().cloned()
    {
        // QA Run 11b: the user's view moves only when the call asks.
        if focus {
            show_tab(&tab, t, cx)?;
        }
        cx.update(|cx| Hub::global(cx).update(cx, |h, cx| h.hold(client, profile.id, cx)));
        // A reused terminal whose connect failed or closed opens again,
        // and the answer waits for it like a fresh one.
        cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        crate::agents::collab_tools::set_state(&tab, opening(&profile), cx);
        let waited = wait_open(&tab, open_wait, cx).await;
        crate::agents::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
        return Ok(cx.update(|cx| {
            let mut out = terminal_answer(client, &tab, &profile, access, cx);
            mark_taken(&mut out, true, false);
            said_wait(&mut out, waited, &tab, cx);
            out
        }));
    } else if pick == Pick::Adopt
        && let Some(tab) = adopt
    {
        cx.update(|cx| {
            let token = Hub::global(cx).read(cx).session_token(client).unwrap_or_default();
            crate::agents::forget_terminal(&tab, cx);
            tab.update(cx, |t, cx| t.end_agent_name(cx));
            crate::agents::retag(&tab, &name, &token, cx);
            Hub::global(cx).update(cx, |h, cx| {
                h.add_terminal(client, &tab, cx);
                h.hold(client, profile.id, cx);
                // An earlier session of this agent's: opened by it.
                h.note_opened(tab.entity_id().as_u64(), &name);
            });
        });
        if focus {
            show_tab(&tab, t, cx)?;
        }
        let title = cx.update(|cx| format!("Took over {}", tab.read(cx).title()));
        // Working while it opens (live retest 4: "idle" during the call).
        let (step, entry) = crate::agents::collab_tools::begin_step(&tab, jnana_terminal::RunBy::Agent, &title, &reason, opening(&profile), cx);
        // A restored terminal opens when shown: wait_ms covers its
        // connecting too, as for a fresh one.
        cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        let waited = wait_open(&tab, open_wait, cx).await;
        say_open_failed(&tab, entry, cx);
        crate::agents::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
        let mut out = cx.update(|cx| {
            let mut out = terminal_answer(client, &tab, &profile, access, cx);
            mark_taken(&mut out, false, true);
            said_wait(&mut out, waited, &tab, cx);
            if let Some(o) = out.as_object_mut() {
                o.entry("step").or_insert(json!(step));
            }
            let blocks = tab.read(cx).blocks();
            out["blocks"] = json!(blocks[blocks.len().saturating_sub(ADOPTED_BLOCKS)..].iter().map(|b| tab_block_json(tab.entity_id(), b, cx)).collect::<Vec<_>>());
            out
        });
        // An adopted terminal's blocks may be another session's: rows only
        // on those this one ran.
        attach_rows(&mut out, client, &tab, false, cx).await;
        return Ok(out);
    }
    let tab = cx
        .update_window(t.window, |_, window, cx| {
            // D2: its registered name on the tab before it opens; QA Run
            // 11b: the user's view stays unless the call asks for focus.
            let identity = Hub::global(cx).read(cx).session_token(client).and_then(|token| crate::agents::details::identity_of(&token, cx));
            ws.update(cx, |w, cx| w.open_agent_terminal(profile.id, agent, identity, focus, window, cx))
        })
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the connection is gone"))?;
    cx.update(|cx| {
        Hub::global(cx).update(cx, |h, cx| {
            h.add_terminal(client, &tab, cx);
            h.hold(client, profile.id, cx);
            h.note_opened(tab.entity_id().as_u64(), &name);
        });
        crate::agents::collab_tools::note_opened_now(tab.entity_id(), cx);
    });
    let title = cx.update(|cx| format!("Opened {}", tab.read(cx).title()));
    let (step, entry) = crate::agents::collab_tools::begin_step(&tab, jnana_terminal::RunBy::Agent, &title, &reason, opening(&profile), cx);
    // Opened now, not when its window is next shown (live retest 5: a
    // fresh terminal stayed unopened through three 30 s waits).
    cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
    let waited = wait_open(&tab, open_wait, cx).await;
    say_open_failed(&tab, entry, cx);
    crate::agents::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
    Ok(cx.update(|cx| {
        let mut out = terminal_answer(client, &tab, &profile, access, cx);
        said_wait(&mut out, waited, &tab, cx);
        // Its step on the Agent page, as every other step's answer says it
        // (QA P20-1: without it a code run's open_terminal step had no page
        // step, and its row sat above the run's head).
        if let Some(o) = out.as_object_mut() {
            o.entry("step").or_insert(json!(step));
        }
        out
    }))
}

/// QA Run 12 (c217, c219, c222): an open_terminal whose terminal didn't
/// connect says so on its Agent page line, with why ("× Failed · didn't
/// connect: Can't reach 10.255.255.1:5432"), never a plain "Opened".
fn say_open_failed(tab: &Entity<TerminalTab>, entry: usize, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let t = tab.read(cx);
        let Some(error) = t.open_error().filter(|_| !session_ready(t)) else { return };
        // Defect 4: the user's Esc is "stopped", never "failed".
        let outcome = if t.stopped_by_user() { "stopped".to_string() } else { open_failed_outcome(error) };
        let connection = t.connection();
        crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, entry, |e| e.outcome = Some(outcome), cx));
    });
}

/// "failed: didn't connect: Can't reach …" (its first line).
pub(crate) fn open_failed_outcome(error: &str) -> String {
    let why = error.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer");
    format!("{} {why}", crate::agent_log::OPEN_FAILED)
}

/// The status while open_terminal waits for the terminal's session:
/// "Opening a terminal on Local Postgres…" (canvas agent-status: Working).
pub(super) fn opening(profile: &ConnectionProfile) -> crate::agent_steps::AgentState {
    crate::agent_steps::AgentState::Working(format!("Opening a terminal on {}…", profile.display_name()))
}

/// Waits up to `wait` for `tab`'s own session to open or fail. The wait
/// covers the keychain prompt too, like the agent-mode prompt: connected
/// once the user answers, `waiting_for: keychain` after `wait`.
async fn wait_open(tab: &Entity<TerminalTab>, wait: Duration, cx: &mut AsyncApp) -> Duration {
    let started = Instant::now();
    let mut kicked = Instant::now();
    // A terminal waiting for Connect: the agent's call asks for it.
    cx.update(|cx| {
        tab.update(cx, |t, cx| {
            if t.is_held() && !t.stopped_by_user() {
                t.release_for_agent(cx);
                t.open_now(cx);
            }
        })
    });
    loop {
        // Live retest 4 (P0): a taken-over or reused terminal whose session
        // was opened for another agent session or access is never "ready"
        // here (it reopens on the next run, not on open_now), and a closed
        // one never opens: neither is waited on. The answer says which.
        let (done, idle) = cx.update(|cx| {
            let t = tab.read(cx);
            // A connect that timed out while macOS's keychain prompt is up
            // isn't the end: wait_ms covers the user's answer to it (live
            // MariaDB retest: waiting_for keychain well before wait_ms).
            let keychain = ConnectionRegistry::global(cx).read(cx).waits_for_keychain(t.connection());
            // Run 12e: the user's Esc ends the wait at once, keychain or
            // not, so the step stops saying Working right away.
            let failed = (t.open_error().is_some() && !keychain) || t.stopped_by_user();
            // Stuck fix: a lost session is not open; a connect past the
            // terminal's own 25 s deadline is not waited on any longer.
            let gave_up = matches!(t.link_state(), jnana_terminal::LinkState::Connecting { since } if since.elapsed() > TERMINAL_CONNECT + Duration::from_secs(1));
            let done = open_wait_over(session_ready(t), failed) || linked(t) || t.is_held() || gave_up;
            (done, !t.is_opening())
        });
        if done || started.elapsed() > wait {
            break;
        }
        // Not opening at all (a terminal that opens when shown, in a
        // window in the background): open it, so wait_ms waits for a
        // connect that is actually going (live retest 5).
        if idle && kicked.elapsed() >= Duration::from_secs(1) {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
            kicked = Instant::now();
        }
        sleep(cx, Duration::from_millis(100)).await;
    }
    started.elapsed()
}

/// What open_terminal waited, when its terminal is still opening: how
/// long, and what it is opening on (live retest 5: three answers said
/// "call again" with nothing about the wait already done).
fn said_wait(out: &mut Value, waited: Duration, tab: &Entity<TerminalTab>, cx: &App) {
    let ms = waited.as_millis() as u64;
    // Always said, an open terminal's 0 too (explore-pg: the reused path
    // had none).
    out["waited_ms"] = json!(ms);
    if out.get("waiting_for") == Some(&json!("keychain")) {
        let name = ConnectionRegistry::global(cx).read(cx).profile(tab.read(cx).connection()).map(|p| p.display_name()).unwrap_or_default();
        out["waited_ms"] = json!(ms);
        out["message"] = json!(format!(
            "Waited {:.1} s (your whole wait_ms) for macOS keychain access for {name}: the user hasn't answered the keychain prompt yet. Call open_terminal again with wait_ms to keep waiting.",
            ms as f64 / 1000.0
        ));
        return;
    }
    if out.get("waiting_for") != Some(&json!("connection")) {
        return;
    }
    let status = connection_status(tab.read(cx).connection(), cx);
    out["waited_ms"] = json!(ms);
    out["message"] = json!(format!(
        "Waited {:.1} s; the terminal's own session is still opening (the connection itself is {status}; a terminal opens a session of its own on it). Call open_terminal again with a longer wait_ms, or call run: a run waits for it too.",
        ms as f64 / 1000.0
    ));
}

/// Whether `open_terminal`'s wait is over before its `wait_ms`: the
/// session opened (`ready`) or failed. Waiting on the keychain is not an
/// end: the user may answer within the wait.
pub(super) fn open_wait_over(ready: bool, failed: bool) -> bool {
    ready || failed
}

/// The terminal's own session is open, for the access it has now: one
/// opened for another agent or access reopens on the next run, so it
/// doesn't count as connected.
fn session_ready(t: &TerminalTab) -> bool {
    t.session().is_some_and(|s| opened_for(s.agent(), t.agent()))
}

/// Whether a session opened for `session_agent` serves the terminal's
/// agent `agent` as it is (the terminal's rule: same name, same
/// read-only). Ask before writes and Always allow are per run, so they
/// never make it reopen.
pub(super) fn opened_for(session_agent: Option<&jnana_db::AgentSession>, agent: Option<&jnana_db::AgentSession>) -> bool {
    match agent {
        Some(a) => session_agent.is_some_and(|s| s.name == a.name && s.read_only == a.read_only),
        None => true,
    }
}

/// The last blocks an adopted terminal's answer gives.
const ADOPTED_BLOCKS: usize = 5;

/// `open_terminal`'s answer.
fn terminal_answer(client: ClientId, tab: &Entity<TerminalTab>, profile: &ConnectionProfile, access: AgentAccess, cx: &App) -> Value {
    let session = Hub::global(cx).read(cx).session_token(client);
    let handle = Hub::global(cx).read(cx).handle_of(client, crate::agents::handles::Kind::Terminal, tab.entity_id().as_u64());
    let t = tab.read(cx);
    let waiting = !linked(t) && ConnectionRegistry::global(cx).read(cx).waits_for_keychain(t.connection());
    let answer = json!({
        // 14g: pass it as terminal (the id stays for one release).
        "handle": handle,
        "terminal": t.title().to_string(),
        "id": tab.entity_id().as_u64(),
        // 14j: keep it; resume { session } takes your tabs back after a
        // new connection.
        "session": session,
        "connection": profile.name,
        "engine": engine_word(profile.engine),
        "access": access.word(),
        // The tab's own session is open, as run and read_terminal say it
        // (live retest 5: open_terminal said false while they said true).
        // `connection_status` is the connection's, as list_connections
        // says it.
        // A lost or still-connecting session is never connected.
        "connected": linked(t),
        "connection_status": connection_status(t.connection(), cx),
        "error": t.open_error(),
        // QA D-I: no "shop=>" while not connected.
        "prompt": prompt_shown(linked(t), t.native_prompt(cx)),
        // Set to true by the reuse and adopt paths; false on a fresh open.
        "reused": false,
        "adopted": false,
    });
    let stale = t.session().is_some() && !session_ready(t);
    let mut answer = with_keychain_wait(answer, waiting);
    if stale {
        // Opened for another agent session or access (a terminal taken
        // over or kept from before): it reopens for you on your first run.
        answer["reopens_on_first_run"] = json!(true);
        answer["message"] = json!(reopens_message(false, false));
    } else if t.is_held() && t.session().is_none() {
        answer["waiting_for"] = json!("user");
        answer["message"] = json!("This terminal is closed or waits for the password, which only the user gives; call open_terminal with new: true for a fresh one.");
    } else if !linked(t) && t.stopped_by_user() {
        stopped_by_user_answer(&mut answer, t.open_error());
    } else if !linked(t)
        && !waiting
        && let Some(e) = t.open_error()
        && e.contains("Connect again once they have answered.")
    {
        // The SSH tunnel asks the user: nothing an agent can answer.
        answer["status"] = json!("waiting_for_user");
        let question = jnana_db::ssh_waiting().into_iter().find(|w| w.profile == t.connection());
        answer["message"] = json!(question.map_or_else(|| e.to_string(), |w| w.question.told()));
    } else if !linked(t)
        && !waiting
        && let Some(e) = t.open_error()
    {
        // QA run 24: a connect that failed read as an ordinary answer
        // (connected false), while its step and the code run counted it
        // failed. Said as what it is: failed, nothing can run here yet.
        answer["status"] = json!("failed");
        answer["message"] = json!(format!(
            "The terminal opened, but Jnana couldn't connect it to {}: {e}. Nothing can run in it until it connects.",
            profile.name
        ));
    }
    with_open_wait(answer)
}

/// QA Run 12 (continued, defect 4): the user pressed Esc while the
/// terminal opened. Their choice, never the agent's error: `stopped`, by
/// the user, with the terminal's own line as the message.
pub(super) fn stopped_by_user_answer(answer: &mut Value, line: Option<&str>) {
    answer["status"] = json!("stopped");
    answer["by"] = json!("user");
    answer["cancelled_by"] = json!("user");
    answer["error"] = Value::Null;
    answer["message"] = json!(line.unwrap_or("The user pressed Esc before the terminal connected. Nothing was sent."));
    let button = if line.is_some_and(|l| l.starts_with("Stopped: you cancelled")) { "Connect" } else { "Try again" };
    answer["next"] = json!(format!("The user stopped this open. Don't open it again on your own; ask the user, or wait for them to press {button}."));
}
