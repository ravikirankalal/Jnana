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

use gpui_kit::{App, AppContext as _, AsyncApp};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ClientId, Hub, Target};
use crate::agent_log::{HELD, HELD_NOT_RUN};
use crate::agent_steps::{AgentState, AgentSteps, Entry, Told};
use crate::workspace::Deciding;

/// Calls that only read what the agent already has (no SQL, no change to
/// any tab, file or setting): they answer while the user decides.
/// `codemode` itself is not held (Run 9): its code acts only through tool
/// calls, and each of those holds on its own, with its own wait, and is
/// listed by name in not_run.
const PASSIVE: &[&str] = &["register", "list_connections", "list_tabs", "read_terminal", "read_file", "recent_runs", "requests", "wait", "wait_transaction", "history_search", "check", "codemode", "stop"];

/// The wait the code gave a step (`wait_ms`, else `wait_s`), kept apart
/// from the whole-run wait the host fills in for the step's own wait.
pub(crate) const CODE_WAIT: &str = "_hold_wait_ms";

/// The wait a call gave: `wait_ms`, else `wait_s` in seconds.
pub(crate) fn given_wait_ms(args: &Value) -> Option<u64> {
    args.get("wait_ms").and_then(Value::as_u64).or_else(|| args.get("wait_s").and_then(Value::as_u64).map(|s| s.saturating_mul(1000)))
}

/// A wait that never ends by itself: a code run's step waits for the user as
/// long as its run lives, and the run's end ends it.
pub(crate) const RUN_LIFE: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// How long `tool` called with `args` waits while held: the wait it gave,
/// else the tool's default (ask_to_run waits 5 minutes for the user; the
/// rest 2 minutes). A step of a code run counts only the wait its code
/// gave; with none it waits as long as its run ([`RUN_LIFE`]).
pub(crate) fn hold_wait(tool: &str, args: &Value) -> Duration {
    let (given, default) = if args.get("_code_step").is_some() {
        (args.get(CODE_WAIT).and_then(Value::as_u64), RUN_LIFE)
    } else {
        let default = if tool == "ask_to_run" { Duration::from_millis(super::collab_tools::USER_WAIT_MS) } else { HOLD_WAIT };
        (given_wait_ms(args), default)
    };
    given.map_or(default, Duration::from_millis)
}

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

/// What holds a call now: what the user is deciding.
fn in_the_way(t: &Target, cx: &mut AsyncApp) -> Option<Deciding> {
    deciding(t, cx)
}

/// How a call came through the hold.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Hold {
    /// Nothing was open: it goes on at once.
    Free,
    /// It waited `ms` while the user decided (`for_what`: "you to close
    /// Preferences"), then goes on.
    Waited { ms: u64, for_what: String },
    /// The wait ended first: this answer, and nothing ran.
    Answer(Value),
}

impl Hold {
    /// What a call that went on after the hold carries to its run and its
    /// answer (Run 9): `_held_ms` and `_held_for` in its args.
    pub(super) fn mark(&self, args: &Value) -> Option<Value> {
        let Hold::Waited { ms, for_what } = self else { return None };
        let mut args = if args.is_object() { args.clone() } else { json!({}) };
        args["_held_ms"] = json!(ms);
        args["_held_for"] = json!(for_what);
        Some(args)
    }
}

/// Adds the hold to a call's answer: `held_ms` and `held_for` ("you to
/// close Preferences") when it waited.
pub(super) fn note_on_answer(answer: &mut Value, args: &Value) {
    if let (Some(ms), Some(obj)) = (args.get("_held_ms").and_then(Value::as_u64), answer.as_object_mut()) {
        obj.insert("held_ms".into(), json!(ms));
        if let Some(what) = args.get("_held_for") {
            obj.insert("held_for".into(), what.clone());
        }
    }
}

/// Holds `tool` while the user decides.
pub(super) async fn hold(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Hold {
    if !holds(tool) {
        return Hold::Free;
    }
    let Some(first) = in_the_way(t, cx) else { return Hold::Free };
    let wait = hold_wait(tool, args);
    let mut connections = cx.update(|cx| connections_of(client, args, cx));
    // Run 10: with no connection of its own (no argument, no terminal
    // yet), it shows on the connection in front: nothing waits unseen.
    if connections.is_empty() {
        connections.extend(cx.update(|cx| t.startup.read(cx).workspace().and_then(|ws| ws.read(cx).front_connection())));
    }
    let before: Vec<(Uuid, AgentState)> = cx.update(|cx| connections.iter().map(|c| (*c, AgentSteps::global(cx).read(cx).state(*c))).collect());
    let mut shown: Option<String> = None;
    let mut show = |d: &Deciding, cx: &mut AsyncApp| {
        if shown.as_deref() == Some(d.waiting.as_str()) {
            return;
        }
        shown = Some(d.waiting.clone());
        let state = AgentState::Waiting(d.waiting.clone());
        cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| connections.iter().for_each(|c| s.set_state(*c, state.clone(), cx))));
        // A code run's paused answers say what holds this step.
        step_held(args, Some(&d.what), cx);
        // Run 9: its terminals' strips say why it waits.
        let rest = d.waiting.strip_prefix("Waiting for ").unwrap_or(&d.waiting).to_string();
        strip_words(client, Some(&rest), cx);
    };
    // Run 10: the held call is listed in the Agent panel from now (a code
    // run's step under its run), waiting, with the words.
    let line = cx.update(|cx| list_held(client, tool, args, &connections, &first, cx));
    show(&first, cx);
    log::debug!("hold: {tool} held ({}), wait {} ms", first.what, wait.as_millis());
    let clock = cx.background_executor().clone();
    let begun = clock.now();
    // A hold ends too when its code run stops or ends: `run_tool` then keeps
    // the call back.
    let still = |cx: &mut AsyncApp| if cx.update(|cx| super::halt::run_over(args, cx)).is_some() { None } else { in_the_way(t, cx) };
    let outcome = held(first, wait, still, |d, cx| show(d, cx), cx).await;
    let ms = clock.now().duration_since(begun).as_millis() as u64;
    log::debug!("hold: {tool} {} after {ms} ms", if outcome.is_some() { "answered user_deciding" } else { "goes on" });
    let for_what = shown.as_deref().map(|w| w.strip_prefix("Waiting for ").unwrap_or(w).to_string()).unwrap_or_default();
    // Its state as it was, unless something else changed it meanwhile.
    step_held(args, None, cx);
    strip_words(client, None, cx);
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
    let result = match &outcome {
        Some(d) => Hold::Answer(answer(tool, args, d)),
        None => Hold::Waited { ms, for_what: for_what.clone() },
    };
    if let Some((connection, ix)) = line {
        cx.update(|cx| end_held_line(connection, ix, outcome.as_ref(), ms, &for_what, &result, cx));
    }
    result
}

/// Marks the code run's step this call is (if it is one) as held by `what`,
/// or no longer held.
fn step_held(args: &Value, what: Option<&str>, cx: &mut AsyncApp) {
    let Some(step) = args.get("_code_step") else { return };
    let (Some(run), Some(n)) = (step.get("run").and_then(Value::as_str), step.get("n").and_then(Value::as_u64)) else { return };
    cx.update(|cx| {
        if let Some(runs) = super::code::run::CodeRuns::try_global(cx) {
            runs.update(cx, |r, _| r.set_held(run, n as u32, what.map(str::to_string)));
        }
    });
}

/// The Agent panel's line for a held call: who, what it would do, waiting
/// ("Waiting for you · to close Preferences"), under its code run.
fn list_held(client: ClientId, tool: &str, args: &Value, connections: &[Uuid], d: &Deciding, cx: &mut App) -> Option<(Uuid, usize)> {
    let connection = *connections.first()?;
    let agent = Hub::try_global(cx).and_then(|h| h.read(cx).client_name(client))?;
    let sql = args.get("sql").and_then(Value::as_str).map(str::to_string);
    let name = args.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    let title = sql.clone().unwrap_or_else(|| tool_words(tool));
    let code_step = args.get("_code_step").and_then(|c| Some((c.get("run")?.as_str()?.to_string(), c.get("n")?.as_u64()? as u32)));
    let rest = d.waiting.strip_prefix("Waiting for you").unwrap_or(&d.waiting).trim();
    let entry = Entry {
        by: jnana_terminal::RunBy::Agent,
        actor: Some(agent),
        title,
        name,
        sql,
        reason: args.get("reason").and_then(Value::as_str).unwrap_or_default().to_string(),
        tag: Some("waiting".into()),
        outcome: Some(format!("{HELD} {rest}")),
        code_step,
        ..Entry::default()
    };
    let told = Told { sub: format!("{}: nothing of it runs until the user is done.", capital(&d.what)), answer: String::new(), at: chrono::Local::now(), failed: false };
    Some((
        connection,
        AgentSteps::global(cx).update(cx, |s, cx| {
            // A connection no agent worked on yet: its header names this one.
            if s.agent(connection).is_none_or(str::is_empty) {
                s.set_agent(connection, entry.actor.as_deref().unwrap_or_default(), cx);
            }
            s.push_told(connection, entry, told, cx)
        }),
    ))
}

/// The held line once the hold ends: not run when the wait ended first
/// ("⊘ Not run · Preferences was open"), else what it waited ("Waited
/// 7.3 s for you to close Preferences") before its own step.
fn end_held_line(connection: Uuid, ix: usize, open: Option<&Deciding>, ms: u64, for_what: &str, result: &Hold, cx: &mut App) {
    let told = match result {
        Hold::Answer(answer) => Some(Told { sub: answer.get("message").and_then(Value::as_str).unwrap_or_default().to_string(), answer: answer.to_string(), at: chrono::Local::now(), failed: false }),
        _ => None,
    };
    AgentSteps::global(cx).update(cx, |s, cx| {
        s.update(
            connection,
            ix,
            |e| match open {
                Some(d) => {
                    e.tag = None;
                    e.outcome = Some(format!("{HELD_NOT_RUN} {}", was_open(&d.what)));
                    e.waited = Some(Duration::from_millis(ms));
                }
                None => {
                    // A quiet line: its own step follows with its block.
                    e.tag = Some(crate::agent_steps::PRESENCE.into());
                    e.outcome = None;
                    e.title = format!("Waited {} for {for_what}", crate::agent_log::duration_words(Duration::from_millis(ms)));
                    e.sql = None;
                }
            },
            cx,
        );
        if let Some(told) = told {
            s.set_told(connection, ix, told, cx);
        }
    });
}

/// "Preferences is open" → "Preferences was open"; "a write card is
/// waiting in Terminal 2" → "a write card was waiting in Terminal 2".
fn was_open(what: &str) -> String {
    what.replacen(" is ", " was ", 1)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A tool's action in words: "open_terminal" → "Open terminal".
fn tool_words(tool: &str) -> String {
    capital(&tool.replace('_', " "))
}

/// The strip of each of `client`'s terminals: "Qa26Bot is waiting for you
/// to close Preferences" while held (`rest`: "you to close Preferences"),
/// its usual words again with `None`.
fn strip_words(client: ClientId, rest: Option<&str>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(hub) = Hub::try_global(cx) else { return };
        let tabs = hub.read(cx).terminals(client);
        for tab in tabs {
            let words = rest.map(|rest| format!("{} is waiting for {rest}", super::name_of_agent(client, &tab, cx)));
            tab.update(cx, |t, cx| t.set_agent_hold_words(words, cx));
        }
    });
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
        for key in ["sql", "input", "file", "path", "terminal", "connection"] {
            if let Some(x) = args.get(key).filter(|x| !x.is_null()) {
                v[key] = x.clone();
            }
        }
        // Run 9: a step of a code run says which.
        if let Some(step) = args.get("_code_step") {
            v["code_run"] = step.get("run").cloned().unwrap_or(Value::Null);
            v["step"] = step.get("n").cloned().unwrap_or(Value::Null);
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
        // Never `stop`: it is what ends the thing being decided on.
        assert!(!holds("stop"), "stop");
        for tool in ["run", "run_file", "describe", "ask_to_run", "open_terminal", "save_file", "batch", "explain", "table_read"] {
            assert!(holds(tool), "{tool}");
        }
        // Run 9: codemode itself isn't held; each call in its code is.
        for tool in ["list_connections", "read_terminal", "wait", "requests", "register", "codemode"] {
            assert!(!holds(tool), "{tool}");
        }
    }

    /// Run 9: a call's own wait (wait_ms, wait_s), its tool's default, and
    /// in code only the wait the code gave, never the whole run's.
    #[test]
    fn a_held_call_waits_as_long_as_it_asked() {
        assert_eq!(hold_wait("run", &json!({ "wait_ms": 3000 })), Duration::from_millis(3000));
        assert_eq!(hold_wait("run", &json!({ "wait_s": 4 })), Duration::from_secs(4));
        assert_eq!(hold_wait("run", &json!({})), HOLD_WAIT);
        assert_eq!(hold_wait("ask_to_run", &json!({})), Duration::from_secs(300));
        let step = json!({ "run": "c4", "n": 2 });
        // The host filled in the whole run's wait; the code gave none.
        assert_eq!(hold_wait("run", &json!({ "_code_step": step, "wait_ms": 1_800_000 })), RUN_LIFE, "as long as its run");
        assert_eq!(hold_wait("run", &json!({ "_code_step": step, "wait_ms": 1_800_000, "_hold_wait_ms": 3000 })), Duration::from_millis(3000));
    }

    /// Run 9: a step of a code run is listed as not run by its own tool and
    /// statement, with its run and step.
    #[test]
    fn a_held_code_step_lists_its_own_statement() {
        let args = json!({ "sql": "select 1", "terminal": "t2", "_code_step": { "run": "c9", "n": 3 } });
        assert_eq!(not_run("run", &args), vec![json!({ "tool": "run", "sql": "select 1", "terminal": "t2", "code_run": "c9", "step": 3 })]);
    }

    /// Run 9: a call that waited carries the time to its run and answer.
    #[test]
    fn a_call_that_waited_says_how_long() {
        assert_eq!(Hold::Free.mark(&json!({})), None);
        let marked = Hold::Waited { ms: 7300, for_what: "you to close Preferences".into() }.mark(&json!({ "sql": "select 1" })).unwrap();
        let mut answer = json!({ "status": "ok" });
        note_on_answer(&mut answer, &marked);
        assert_eq!(answer, json!({ "status": "ok", "held_ms": 7300, "held_for": "you to close Preferences" }));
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
