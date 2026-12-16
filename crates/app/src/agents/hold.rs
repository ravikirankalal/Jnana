//! Nothing starts while the user is deciding (the user's rule, 16 Dec): a
//! tool call that arrives while Preferences, any dialog, sheet or popover,
//! or a prompt waiting for the user is open
//! ([`crate::Workspace::user_is_deciding`]) holds until the user is done,
//! then goes on as usual, under whatever they changed meanwhile (its checks
//! run after the hold). If its wait ends first, it answers `needs_user`
//! with `needs: "user_deciding"`, what is open, and what didn't run. Only a
//! call's start holds: a run already going on finishes. Meanwhile the
//! agent's state says what it waits for ("Waiting for you to close
//! Preferences"), where Line 2, the status bar and the Agent panel already
//! show waiting.

use std::time::Duration;

use gpui_kit::{AppContext as _, AsyncApp};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentState, AgentSteps};
use crate::workspace::Deciding;

/// Calls that only read what the agent already has (no SQL, no change to
/// any tab, file or setting): they answer while the user decides.
const PASSIVE: &[&str] = &["register", "list_connections", "list_tabs", "read_terminal", "read_file", "recent_runs", "requests", "wait", "wait_transaction", "history_search", "check"];

/// How long a held call waits for the user, unless it gives `wait_ms`.
const HOLD_WAIT: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(100);

/// Whether `tool` holds while the user decides.
pub(super) fn holds(tool: &str) -> bool {
    !PASSIVE.contains(&tool)
}

/// What the user is deciding in `t`'s window now.
pub(super) fn deciding(t: &Target, cx: &mut AsyncApp) -> Option<Deciding> {
    let ws = cx.update(|cx| t.startup.read(cx).workspace())?;
    cx.update_window(t.window, |_, window, cx| crate::Workspace::user_is_deciding(&ws, window, cx)).ok().flatten()
}

/// Holds `tool` while the user decides. `None`: go on (nothing open, or the
/// user is done); `Some(answer)`: the wait ended first, and nothing ran.
pub(super) async fn hold(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Value> {
    if !holds(tool) {
        return None;
    }
    let first = deciding(t, cx)?;
    // The call's own wait: its wait_ms, else the tool's default (ask_to_run
    // waits 5 minutes for the user; the rest as run).
    let default = if tool == "ask_to_run" { Duration::from_millis(super::collab_tools::USER_WAIT_MS) } else { HOLD_WAIT };
    let wait = args.get("wait_ms").and_then(Value::as_u64).map_or(default, Duration::from_millis);
    let connections = cx.update(|cx| connections_of(client, args, cx));
    let before: Vec<(Uuid, AgentState)> = cx.update(|cx| connections.iter().map(|c| (*c, AgentSteps::global(cx).read(cx).state(*c))).collect());
    let mut shown: Option<String> = None;
    let mut show = |d: &Deciding, cx: &mut AsyncApp| {
        if shown.as_deref() == Some(d.waiting.as_str()) {
            return;
        }
        shown = Some(d.waiting.clone());
        let state = AgentState::Waiting(d.waiting.clone());
        cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| connections.iter().for_each(|c| s.set_state(*c, state.clone(), cx))));
    };
    show(&first, cx);
    log::debug!("hold: {tool} held ({}), wait {} ms", first.what, wait.as_millis());
    let begun = std::time::Instant::now();
    let outcome = held(first, wait, |cx| deciding(t, cx), |d, cx| show(d, cx), cx).await;
    log::debug!("hold: {tool} {} after {} ms", if outcome.is_some() { "answered user_deciding" } else { "goes on" }, begun.elapsed().as_millis());
    // Its state as it was, unless something else changed it meanwhile.
    if let Some(words) = shown {
        cx.update(|cx| {
            AgentSteps::global(cx).update(cx, |s, cx| {
                for (c, was) in before {
                    if s.state(c) == AgentState::Waiting(words.clone()) {
                        s.set_state(c, was, cx);
                    }
                }
            })
        });
    }
    outcome.map(|d| answer(tool, args, &d))
}

/// The hold itself: polls `now` until nothing is open (twice in a row, so
/// what the user changed on closing applies first) or `wait` ends.
/// `None`: go on; `Some`: what was still open when the wait ended.
pub(super) async fn held(
    first: Deciding,
    wait: Duration,
    mut now: impl FnMut(&mut AsyncApp) -> Option<Deciding>,
    mut changed: impl FnMut(&Deciding, &mut AsyncApp),
    cx: &mut AsyncApp,
) -> Option<Deciding> {
    // The executor's clock (a test's advances with it).
    let clock = cx.background_executor().clone();
    let begun = clock.now();
    let mut open = first;
    let mut clear = 0;
    loop {
        super::tools::sleep(cx, POLL).await;
        match now(cx) {
            Some(d) => {
                clear = 0;
                if d != open {
                    changed(&d, cx);
                    open = d;
                }
            }
            None => {
                clear += 1;
                if clear >= 2 {
                    return None;
                }
            }
        }
        if clock.now().duration_since(begun) > wait {
            return Some(open);
        }
    }
}

/// The connections the held call's agent shows its state on: its
/// terminals' and the one the call names.
fn connections_of(client: ClientId, args: &Value, cx: &gpui_kit::App) -> Vec<Uuid> {
    let mut out: Vec<Uuid> = Hub::try_global(cx).map(|h| h.read(cx).terminals(client).iter().map(|t| t.read(cx).connection()).collect()).unwrap_or_default();
    if let Some(id) = args.get("connection").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()) {
        out.push(id);
    }
    out.sort();
    out.dedup();
    out
}

/// The answer when the wait ended while the user was still deciding.
pub(super) fn answer(tool: &str, args: &Value, d: &Deciding) -> Value {
    let mut what = d.what.clone();
    if let Some(first) = what.get(..1) {
        what = format!("{}{}", first.to_uppercase(), &what[1..]);
    }
    json!({
        "status": "needs_user",
        "needs": "user_deciding",
        "open": d.what,
        "message": format!("{what}, so nothing ran: no agent action starts while the user decides in Jnana. Call again once they're done."),
        "not_run": not_run(tool, args),
        "retry_after_ms": super::asks::RETRY_AFTER_MS,
    })
}

/// What the held call would have done, listed as not run.
fn not_run(tool: &str, args: &Value) -> Vec<Value> {
    let one = |tool: &str, args: &Value| {
        let mut v = json!({ "tool": tool });
        for key in ["sql", "file", "terminal", "connection"] {
            if let Some(x) = args.get(key).filter(|x| !x.is_null()) {
                v[key] = x.clone();
            }
        }
        v
    };
    match args.get("steps").and_then(Value::as_array) {
        Some(steps) if tool == "batch" => steps.iter().map(|s| one(s.get("tool").and_then(Value::as_str).unwrap_or("?"), s.get("args").unwrap_or(&Value::Null))).collect(),
        _ => vec![one(tool, args)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn prefs() -> Deciding {
        Deciding { what: "Preferences is open".into(), waiting: "Waiting for you to close Preferences".into() }
    }

    #[test]
    fn only_calls_that_act_hold() {
        for tool in ["run", "run_file", "describe", "ask_to_run", "open_terminal", "save_file", "batch", "stop", "explain", "table_read"] {
            assert!(holds(tool), "{tool}");
        }
        for tool in ["list_connections", "read_terminal", "wait", "requests", "register"] {
            assert!(!holds(tool), "{tool}");
        }
    }

    /// The wait ended with Preferences open: needs_user, user_deciding,
    /// what is open, and what didn't run.
    #[test]
    fn a_call_whose_wait_ends_answers_user_deciding() {
        let out = answer("run", &json!({ "sql": "select 1", "terminal": 3 }), &prefs());
        assert_eq!((out["status"].as_str(), out["needs"].as_str()), (Some("needs_user"), Some("user_deciding")));
        assert!(out["message"].as_str().unwrap().starts_with("Preferences is open, so nothing ran"), "{out}");
        assert_eq!(out["not_run"], json!([{ "tool": "run", "sql": "select 1", "terminal": 3 }]));
        let batch = answer("batch", &json!({ "steps": [{ "tool": "run", "args": { "sql": "a" } }, { "tool": "describe", "args": {} }] }), &prefs());
        assert_eq!(batch["not_run"], json!([{ "tool": "run", "sql": "a" }, { "tool": "describe" }]));
    }

    /// A held call goes on once Preferences closes (two clear looks), and
    /// a change of what is open updates the waiting words.
    /// One poll of the hold (each look sleeps 100 ms on the test clock).
    fn tick(cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(150));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_held_call_goes_on_after_close(cx: &mut TestAppContext) {
        let open: Rc<RefCell<Option<Deciding>>> = Rc::new(RefCell::new(Some(prefs())));
        let seen: Rc<RefCell<Vec<String>>> = Rc::default();
        let done: Rc<RefCell<Option<Option<Deciding>>>> = Rc::default();
        let (o, s, d) = (open.clone(), seen.clone(), done.clone());
        cx.spawn(move |mut cx: gpui_kit::AsyncApp| async move {
            let r = held(prefs(), Duration::from_secs(60), move |_| o.borrow().clone(), move |d, _| s.borrow_mut().push(d.waiting.clone()), &mut cx).await;
            *d.borrow_mut() = Some(r);
        })
        .detach();
        tick(cx);
        tick(cx);
        assert!(done.borrow().is_none(), "held while Preferences is open");
        *open.borrow_mut() = Some(Deciding { what: "a dialog is open in Jnana".into(), waiting: "Waiting for you to close the dialog".into() });
        tick(cx);
        assert_eq!(*seen.borrow(), ["Waiting for you to close the dialog"]);
        *open.borrow_mut() = None;
        for _ in 0..4 {
            tick(cx);
        }
        assert_eq!(*done.borrow(), Some(None), "it goes on");
    }

    /// The wait ends first: what is still open comes back.
    #[gpui_kit::test]
    fn a_held_call_ends_with_what_is_open(cx: &mut TestAppContext) {
        let done: Rc<RefCell<Option<Option<Deciding>>>> = Rc::default();
        let d = done.clone();
        cx.spawn(move |mut cx: gpui_kit::AsyncApp| async move {
            let r = held(prefs(), Duration::from_secs(1), |_| Some(prefs()), |_, _| {}, &mut cx).await;
            *d.borrow_mut() = Some(r);
        })
        .detach();
        for _ in 0..12 {
            tick(cx);
        }
        assert_eq!(*done.borrow(), Some(Some(prefs())));
    }
}
