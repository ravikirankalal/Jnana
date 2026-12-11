//! The Agent page headless, as QA round 2 of the agent activity looks at
//! it (canvas "Jnana: agent activity", phase 16): threads and their
//! breaks, the header's Left and Released with Release itself, refusals
//! and pointers, presence, Jnana's automatic COMMIT and rollback, an async
//! question end to end, narrow panels and the light theme. The real
//! `Workspace` in a test window (see `common`): no app window, no
//! database, the suite's own temporary settings.
//!
//! Run: `cargo test -p jnana --test app agent_page::`.

use std::rc::Rc;

use crate::common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, Entity, Pixels, TestAppContext, Window, px};
use jnana::agent_steps::{AgentSteps, Entry, Told};
use jnana_terminal::{RunBy, TerminalTab};
use jnana_ui::{AgentTone, PaneLayout, Tone};
use serde_json::json;

const AGENT: &str = "Claude Code";

/// Every label's words in the last frame (drawn, scrolled into view or not).
fn labels(w: &Window) -> Vec<String> {
    w.find_all_by_role(gpui_kit::Role::Label).iter().filter_map(|e| e.value().map(str::to_string)).collect()
}

/// Whether the page says `words`: on their own, or led by who did it
/// (an entry outside a thread reads "Claude Code left …", "Jnana
/// committed …", "You released …" as one line).
fn has(w: &Window, words: &str) -> bool {
    labels(w).iter().any(|l| l == words || ["You", "Jnana", "Codex", AGENT].iter().any(|who| l.strip_prefix(who).and_then(|r| r.strip_prefix(' ')) == Some(words)))
}

fn count(w: &Window, words: &str) -> usize {
    labels(w).iter().filter(|l| *l == words).count()
}

/// Agent mode on for the test connection, with `AGENT` working there.
fn agent_on(cx: &mut TestAppContext) {
    let id = profile().id;
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, AGENT, cx));
        jnana::agent_mode::AgentMode::set(id, true, cx);
    });
    cx.run_until_parked();
}

/// A terminal on the test connection (⌃`) whose runs never finish.
fn open_terminal(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    ui.press(cx, "ctrl-`");
    let tab = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.simulate(Rc::new(|_| None))));
    tab
}

/// `AGENT`'s session holds the test connection and has `tab` as its own
/// terminal, as after its `open_terminal`; it connected there.
fn agent_with_terminal(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    let id = profile().id;
    let tab = open_terminal(ui, cx);
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::give_terminal_for_test(&tab, cx);
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(id, AGENT, cx);
            s.arrive(id, cx);
        });
        jnana::agent_mode::AgentMode::set(id, true, cx);
    });
    cx.run_until_parked();
    tab
}

/// The terminal as the log names it ("Terminal", without the agent's name).
fn tab_name(tab: &Entity<TerminalTab>, cx: &mut TestAppContext) -> String {
    tab.read_with(cx, |t, _| jnana::agent_log::tab_label(t.title().as_ref(), AGENT))
}

/// A step of `AGENT`'s that ran a named query.
fn step(n: u32, why: &str) -> Entry {
    Entry {
        step: Some(n),
        by: RunBy::Agent,
        actor: Some(AGENT.into()),
        title: format!("select {n}"),
        reason: why.into(),
        name: Some(format!("Count {n}")),
        outcome: Some("1 row".into()),
        ..Entry::default()
    }
}

fn status(ui: &Ui, cx: &mut TestAppContext) -> (String, Option<AgentTone>, bool, Option<String>) {
    let id = profile().id;
    ui.workspace.read_with(cx, |ws, cx| ws.agent_status_for_test(id, cx))
}

/// 1. Threads: another agent's refusal ends Claude Code's thread and the
/// next step starts a head of its own; a presence line stands alone
/// between two threads; 10 quiet minutes put "12 min later" and a new
/// head; a step with another reason than its thread's has its own Why.
#[gpui_kit::test]
fn threads_split_on_another_agent_presence_and_a_quiet_break(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    agent_on(cx);
    let codex = Entry { by: RunBy::Agent, actor: Some("Codex".into()), title: "Was refused".into(), outcome: Some("not run: connection busy".into()), ..Entry::default() };
    let stamp = "At once, because you always allow Claude Code on shop (test).";
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, step(1, "count today’s orders"), cx);
            s.push(id, step(2, "count today’s orders"), cx);
            s.push(id, codex, cx);
            s.push(id, step(3, "count today’s orders"), cx);
            s.push(id, step(4, "check which are paid"), cx);
            s.push(id, Entry::presence(RunBy::Jnana, None, "Turned agent mode on".into(), stamp), cx);
            s.push(id, step(5, "mark the paid ones"), cx);
            s.push(id, step(6, "mark the paid ones"), cx);
            // Seconds apart, then 12 quiet minutes before step 6.
            let t0 = chrono::Local::now() - chrono::Duration::minutes(30);
            for ix in 0..7 {
                s.set_time_for_test(id, ix, t0 + chrono::Duration::seconds(ix as i64), cx);
            }
            s.set_time_for_test(id, 7, t0 + chrono::Duration::seconds(6) + chrono::Duration::minutes(12), cx);
        });
    });
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        let all = labels(w);
        let heads = |prefix: &str| all.iter().filter(|l| l.starts_with(prefix)).count();
        assert_eq!(heads("steps 1–2 · "), 1, "Claude Code's first thread: {all:?}");
        assert_eq!(heads("steps 3–4 · "), 1, "after Codex's refusal, a new head: {all:?}");
        assert_eq!(heads("step 5 · "), 1, "after the presence line, a new head: {all:?}");
        assert_eq!(heads("step 6 · "), 1, "after the break, a new head: {all:?}");
        assert!(w.try_find("agent-entry-2-mark").is_some(), "Codex's refusal stands alone with its own mark");
        assert_eq!(w.find("agent-break-10").label(), Some("12 min later"), "the break between steps 5 and 6");
        assert_eq!(count(w, "Why: “check which are paid”"), 1, "step 4's own reason, under its thread's: {all:?}");
        assert_eq!(count(w, "Why: “mark the paid ones”"), 2, "each of the last two heads says why: {all:?}");
        assert!(has(w, stamp), "the presence line says why it wasn't the user's doing: {all:?}");
        for ix in 0..8 {
            assert!(w.try_find(format!("agent-entry-{ix}")).is_some(), "entry {ix} drawn");
        }
    });
}

/// 2. The header: Left (its client went, it still holds the connection:
/// a ring, no Stop, the strips' chip says when it frees), then Release on
/// the page: the confirmation names the terminal that becomes the user's;
/// confirmed, the hold ends, the terminal is the user's, and the header
/// says Released (a ring, no Stop, no chip). An agent terminal whose
/// session is gone is "finished", and its Close closes it.
#[cfg(unix)]
#[gpui_kit::test]
fn the_header_says_left_then_released_and_release_gives_the_terminal_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let name = profile().display_name();
    let terminal = agent_with_terminal(&ui, cx);
    let weak = terminal.downgrade();
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, Entry { tab: Some(weak), ..step(1, "count today’s orders") }, cx)));
    cx.run_until_parked();

    // Left.
    cx.update(jnana::agents::leave_for_test);
    cx.run_until_parked();
    let (title, tone, ring, chip) = status(&ui, cx);
    assert_eq!(title, format!("{AGENT} left; it still holds {name}"));
    assert_eq!((tone, ring), (Some(AgentTone::Left), true), "Left: its dot is a ring");
    assert!(chip.as_deref().is_some_and(|c| c.starts_with("Left · frees at ")), "the strips' chip: {chip:?}");
    assert!(!terminal.read_with(cx, |t, _| t.agent_connected()), "its terminal says it left");
    ui.look(cx, |w, _| {
        assert!(has(w, &title), "the header says it: {:?}", labels(w));
        assert!(!shown(w, "agent-stop-all"), "no Stop: it isn't working");
        assert!(has(w, "Its terminals wait for it; release them now if you want them"), "the hold line: {:?}", labels(w));
        assert!(has(w, "left (its session ended)"), "the log says it left: {:?}", labels(w));
    });

    // Release, from the page: the confirmation names what becomes yours.
    let ws = ui.workspace.clone();
    ui.act(cx, |window, cx| ws.update(cx, |ws, cx| ws.request_release(id, window, cx)));
    let yours = format!("Its {} becomes yours. Nothing in it is closed.", tab_name(&terminal, cx));
    ui.look(cx, |w, _| {
        assert!(shown(w, "agent-release-confirm"), "the confirmation is open");
        assert!(has(w, &yours), "it names the terminal: {:?}", labels(w));
    });
    ui.click(cx, "agent-release-confirm");
    assert!(cx.update(|cx| jnana::agents::holder(id, cx)).is_none(), "the hold ended");
    assert!(terminal.read_with(cx, |t, _| t.agent().is_none() && t.last_agent().is_none()), "its terminal is the user's now");
    let (title, tone, ring, chip) = status(&ui, cx);
    assert_eq!(title, format!("No agent holds {name}"));
    assert_eq!((tone, ring, chip), (None, true, None), "Released: a ring, no chip");
    ui.look(cx, |w, _| {
        assert!(has(w, &title), "the header says it: {:?}", labels(w));
        assert!(!shown(w, "agent-stop-all") && !shown(w, "agent-release-button"), "no Stop, nothing to release");
        assert!(has(w, &format!("released {name} from {AGENT}")), "your line in the log: {:?}", labels(w));
    });

    // A terminal of an agent whose session is gone: finished, and closed.
    let other = open_terminal(&ui, cx);
    let agent = jnana_db::AgentSession { name: AGENT.into(), read_only: false, ask_writes: false, environment: String::new() };
    ui.act(cx, |_, cx| other.update(cx, |t, cx| t.set_agent(agent, cx)));
    ui.look(cx, |w, _| {
        assert!(has(w, "1 agent terminal is finished"), "the finished row: {:?}", labels(w));
        assert!(shown(w, "agent-close-finished"));
    });
    ui.click(cx, "agent-close-finished");
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs()).contains(&other), "Close closed it");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs()).contains(&terminal), "the user's terminal stays");
}

/// 3. A write refused on a Read only connection is in the log as not run
/// ("Not run: read only"), never a result; a Production write waiting for
/// its typed name points there ("Type its name in Terminal").
#[cfg(unix)]
#[gpui_kit::test]
fn a_read_only_refusal_is_not_run_and_a_production_write_points_to_its_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    let weak = terminal.downgrade();
    // As the refusal is recorded (agents::record: the agent's own line,
    // with what it was told).
    cx.update(|cx| {
        let entry = Entry {
            by: RunBy::Agent,
            actor: Some(AGENT.into()),
            title: "Was refused".into(),
            name: Some("Void order 4".into()),
            tab: Some(weak),
            outcome: Some("not run: read only".into()),
            ..Entry::default()
        };
        let told = Told { sub: "shop (test) is Read only for agents, so it wasn’t sent.".into(), answer: r#"{"error":{"code":"read_only"}}"#.into(), at: chrono::Local::now(), failed: false };
        AgentSteps::global(cx).update(cx, |s, cx| s.push_told(id, entry, told, cx));
    });
    // The real run of a write on Production waits for its name.
    ui.act(cx, |window, cx| {
        terminal
            .update(cx, |t, cx| t.ask_approval("delete from orders where id = 4", "void order 4", Some(2), jnana_terminal::ApprovalKind::Real { commits: false }, Some(PROFILE_NAME.into()), window, cx))
            .expect("the card waits");
    });
    let at = tab_name(&terminal, cx);
    ui.look(cx, |w, _| {
        assert!(has(w, "was refused “Void order 4”"), "it says it was refused: {:?}", labels(w));
        assert!(has(w, "Not run: read only"), "its result is not run: {:?}", labels(w));
        assert!(!labels(w).iter().any(|l| l == "ran “Void order 4”"), "never a result");
        assert!(has(w, &format!("Type its name in {at}")), "the pointer to its name: {:?}", labels(w));
        assert!(has(w, "wants to delete"), "the waiting write: {:?}", labels(w));
    });
}

/// 4. Presence: the user turns agent mode off on the terminal's switch
/// ("You turned agent mode off", then "Claude Code stopped"), back on, it
/// connects again, and its client goes ("left").
#[cfg(unix)]
#[gpui_kit::test]
fn presence_says_mode_off_stopped_and_left(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    ui.act(cx, |_, cx| terminal.update(cx, |_, cx| cx.emit(jnana_terminal::TerminalEvent::SetAgentMode(false))));
    let titles = |cx: &mut TestAppContext| cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().map(|e| e.title.clone()).collect::<Vec<_>>());
    let now = titles(cx);
    let off = now.iter().position(|t| t == "You turned agent mode off").expect("your line");
    assert_eq!(now.get(off + 1).map(String::as_str), Some("Claude Code stopped"), "then the agent stopped: {now:?}");
    ui.act(cx, |_, cx| terminal.update(cx, |_, cx| cx.emit(jnana_terminal::TerminalEvent::SetAgentMode(true))));
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.arrive(id, cx)));
    cx.update(jnana::agents::leave_for_test);
    cx.run_until_parked();
    assert_eq!(titles(cx).last().map(String::as_str), Some("Claude Code left (its session ended)"));
    ui.look(cx, |w, _| {
        let all = labels(w);
        for words in ["You turned agent mode off", "Claude Code stopped", "You turned agent mode on", "Claude Code connected", "Claude Code left (its session ended)"] {
            assert!(all.iter().any(|l| l == words), "{words:?} in the log, one line: {all:?}");
        }
    });
}

/// 5. Jnana's automatic COMMIT (Always allow commits) and an automatic
/// rollback are Jnana's lines on the agent's thread: the thread goes on
/// across them (one head), each with its result and what the agent was
/// told.
#[cfg(unix)]
#[gpui_kit::test]
fn jnanas_automatic_commit_and_rollback_stay_on_the_agents_thread(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let name = profile().display_name();
    let terminal = agent_with_terminal(&ui, cx);
    let write = |n: u32| Entry {
        title: "update orders set paid = true".into(),
        name: Some("Mark paid".into()),
        tab: Some(terminal.downgrade()),
        outcome: Some("UPDATE 3".into()),
        ..step(n, "mark the paid ones")
    };
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.push(id, write(1), cx));
        jnana::agents::note_commit_for_test(&terminal, Some(1), r#"{"commit":{"status":"committed"}}"#, cx);
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, write(2), cx);
            // As wait_tools records Jnana's rollback of a session that ended.
            let entry = Entry { by: RunBy::Jnana, title: "Rolled back the open transaction".into(), tab: Some(terminal.downgrade()), outcome: Some("rolled back automatically".into()), ..Entry::default() };
            let told = Told { sub: "In Terminal, the connection's session ended: 3 row changes undone.".into(), answer: r#"{"transaction_lost":{}}"#.into(), at: chrono::Local::now(), failed: false };
            s.push_told(id, entry, told, cx);
        });
    });
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        let all = labels(w);
        assert_eq!(all.iter().filter(|l| l.starts_with("steps 1–2 · ")).count(), 1, "one thread across Jnana's lines: {all:?}");
        assert!(has(w, "committed “Mark paid”"), "Jnana's commit: {all:?}");
        assert!(has(w, "Committed automatically"), "its result: {all:?}");
        assert!(has(w, &format!("Committed at once, because you always allow {AGENT}’s commits on {name}.")), "why it didn't ask: {all:?}");
        assert!(has(w, "rolled back the open transaction") && has(w, "Rolled back automatically"), "Jnana's rollback: {all:?}");
    });
}

/// 6. An async ask_user on the page: while it waits, a pointer only (no
/// quote, nothing to open) and the step carries the at-once `pending`;
/// answered, the question is quoted and the step still has what the agent
/// heard (`pending`); `wait` collects the answer onto the step ("You
/// answered: “…”", the exact answer to open); a second `wait` fails and
/// changes nothing.
#[cfg(unix)]
#[gpui_kit::test]
fn an_async_question_points_then_quotes_the_answer_wait_collected(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    let mut acx = cx.to_async();
    let (request, ix) = futures::executor::block_on(jnana::agents::ask_async_for_test(&terminal, "Go on with the archive?", &mut acx));
    cx.run_until_parked();
    let told = |cx: &mut TestAppContext| cx.update(|cx| AgentSteps::global(cx).read(cx).told(id, ix).map(|t| t.answer.clone()));
    let pending = json!({ "request": request, "status": "pending" }).to_string();
    assert_eq!(told(cx), Some(pending.clone()), "the answer it got at once");
    let at = tab_name(&terminal, cx);
    ui.look(cx, |w, _| {
        assert!(has(w, "asks you a question"), "{:?}", labels(w));
        assert!(has(w, &format!("Answer in {at}")), "a pointer to where: {:?}", labels(w));
        assert!(!has(w, "“Go on with the archive?”"), "no quote while it waits");
        assert!(w.try_find(format!("agent-entry-{ix}-answer")).is_none(), "nothing to open while it waits");
    });

    cx.update(|cx| jnana::agents::answer_async_for_test(&request, id, ix, "Only the shipped ones", cx));
    cx.run_until_parked();
    assert_eq!(told(cx), Some(pending), "the agent hasn't heard the answer yet");
    ui.look(cx, |w, _| {
        assert!(has(w, "asked you a question") && has(w, "“Go on with the archive?”"), "answered: quoted once: {:?}", labels(w));
        assert!(!labels(w).iter().any(|l| l.starts_with("Answer in ")), "no pointer once answered");
    });

    let got = futures::executor::block_on(jnana::agents::wait_for_test(&request, &mut acx));
    cx.run_until_parked();
    assert_eq!(got["answer"], json!("Only the shipped ones"), "{got}");
    let collected = told(cx).expect("the step carries what wait collected");
    assert_eq!(collected, got.to_string());
    ui.look(cx, |w, _| {
        assert!(has(w, "You answered: “Only the shipped ones”"), "{:?}", labels(w));
        assert!(w.try_find(format!("agent-entry-{ix}-answer")).is_some(), "its exact answer opens");
    });
    let again = futures::executor::block_on(jnana::agents::wait_for_test(&request, &mut acx));
    assert!(again.get("error").is_some() || again.get("code").is_some(), "collected once: {again}");
    assert_eq!(told(cx), Some(collected), "the failed wait changed nothing");
}

/// The four tabs of the log, by their words, with their bounds.
fn tab_bounds(w: &Window) -> Vec<(String, gpui_kit::Bounds<Pixels>)> {
    let bar = ElementId::from("agent-filter");
    ["All", "Needs you", "Changes", "Problems"]
        .iter()
        .map(|label| {
            let tab = w.find_all_by_label(label).into_iter().find(|e| e.path().contains(&bar)).unwrap_or_else(|| panic!("the {label} tab"));
            (label.to_string(), tab.bounds())
        })
        .collect()
}

/// 7. Narrow panels (QA at ~247 pt, the page as the panel opens, and ~370
/// pt, a window opened with a wider sidebar): the step rail's label is one
/// line; no entry, place link or time runs past the panel's right edge;
/// the tabs keep their whole labels (the same width in both) and, where
/// they don't all fit, the bar scrolls to the one picked; at 370 all four
/// show. A count shows above 0 only, and All always says its own.
#[cfg(unix)]
#[gpui_kit::test]
fn the_agent_page_fits_a_narrow_panel(cx: &mut TestAppContext) {
    let _layout = own_layout();
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            for n in 1..=4 {
                let entry = Entry {
                    name: Some(format!("Find the late refunds of the last quarter, part {n}")),
                    tab: Some(terminal.downgrade()),
                    ..step(n, "find the refunds that are late and say how late each one is")
                };
                s.push(id, entry, cx);
            }
            let refused = Entry { outcome: Some("not run: read only".into()), tab: Some(terminal.downgrade()), ..step(5, "void the late ones") };
            s.push(id, refused, cx);
        });
    });
    cx.run_until_parked();

    // What QA looks at, at the page's width now; `all_fit`: all four tabs
    // should show.
    let measure = |ui: &Ui, cx: &mut TestAppContext, all_fit: bool| {
        ui.look(cx, |w, _| {
            let page = w.find("agent-page").bounds();
            let width = f32::from(page.size.width).round();
            let edge = page.right() + px(0.5);
            let all = labels(w);
            // The rail's label ("5 steps in 10 min"): one line.
            let rail = w.find_all_by_role(gpui_kit::Role::Label).into_iter().find(|e| e.value().is_some_and(|v| v.ends_with(" in 10 min"))).expect("the rail's label");
            assert!(rail.bounds().size.height < px(24.), "at {width}: the rail's label is one line: {:?}", rail.bounds());
            for ix in 0..6 {
                if let Some(e) = w.try_find(format!("agent-entry-{ix}")) {
                    assert!(e.bounds().right() <= edge, "at {width}: entry {ix} ends inside the panel: {:?} vs {page:?}", e.bounds());
                }
                if let Some(e) = w.try_find(format!("agent-entry-{ix}-where")) {
                    assert!(e.bounds().right() <= edge, "at {width}: entry {ix}'s place link ends inside the panel: {:?} vs {page:?}", e.bounds());
                }
            }
            let times: Vec<_> = w.find_all_by_role(gpui_kit::Role::Label).into_iter().filter(|e| e.value().is_some_and(|v| v.len() == 8 && v.as_bytes()[2] == b':' && v.as_bytes()[5] == b':')).collect();
            assert!(!times.is_empty(), "the entries' times: {all:?}");
            for t in &times {
                assert!(t.bounds().right() <= edge, "at {width}: a time ends inside the panel: {:?} vs {page:?}", t.bounds());
            }
            // Counts: All's, and Problems' 1; none for the empty tabs.
            let bar = ElementId::from("agent-filter");
            let counts: Vec<String> = w.find_all_by_role(gpui_kit::Role::Label).into_iter().filter(|e| e.path().contains(&bar)).filter_map(|e| e.value().map(str::to_string)).filter(|v| v.chars().all(|c| c.is_ascii_digit())).collect();
            assert_eq!(counts, ["6", "1"], "at {width}: All's count, then Problems'");
            let tabs = tab_bounds(w);
            if all_fit {
                for (label, b) in &tabs {
                    assert!(b.right() <= edge && b.left() >= page.left(), "at {width}: {label} shows whole: {b:?} vs {page:?}");
                }
            }
            (width, page, tabs)
        })
    };

    // The panel as it opens (16.5 rem): the page is about 247 px wide.
    let (narrow_width, page, narrow) = measure(&ui, cx, false);
    assert!((240. ..=255.).contains(&narrow_width), "the default page is QA's ~247: {narrow_width}");
    let (_, last) = &narrow[3];
    assert!(last.right() > page.right(), "at {narrow_width} the four don't fit: Problems is past the edge until picked");
    // Picked with the keyboard, the bar brings it into view.
    ui.click_label(cx, "All");
    ui.press(cx, "end");
    ui.press(cx, "enter");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.agent_log_tab()), "Problems");
    // The kit's reveal travels over a few frames.
    for _ in 0..40 {
        cx.executor().advance_clock(std::time::Duration::from_millis(20));
        std::thread::sleep(std::time::Duration::from_millis(20));
        ui.look(cx, |w, _| w.refresh());
        cx.run_until_parked();
    }
    ui.look(cx, |w, _| {
        let page = w.find("agent-page").bounds();
        let (_, problems) = &tab_bounds(w)[3];
        assert!(problems.right() <= page.right() + px(0.5), "the bar scrolled to Problems: {problems:?} vs {page:?}");
    });
    ui.press(cx, "home");
    ui.press(cx, "enter");

    // A wider panel (~370 px page): a window opened with the sidebar the
    // user left wider (the split takes its width when it opens).
    // The page is the sidebar's whole width (16.5 rem, 247.5 px, as it
    // opens).
    cx.update(|cx| PaneLayout::update(cx, |l| l.set_sidebar_width(px(370.))));
    let wide = open_second_window(cx);
    let (wide_width, _, wide_tabs) = measure(&wide, cx, true);
    assert!((365. ..=375.).contains(&wide_width), "the wider page is QA's ~370: {wide_width}");
    // The tabs keep their width at ~247 (labels never cut): they scroll.
    for ((label, w370), (_, w247)) in wide_tabs.iter().zip(&narrow) {
        assert!((w370.size.width - w247.size.width).abs() < px(0.5), "{label} keeps its width: {w370:?} at {wide_width}, {w247:?} at {narrow_width}");
    }
    cx.update(|cx| PaneLayout::update(cx, |l| *l = PaneLayout::default()));
}

/// Another Jnana window in this test's App, opened as `common::boot`
/// opens one (its connection open): it takes the layout as it is now.
fn open_second_window(cx: &mut TestAppContext) -> Ui {
    use gpui_kit::AppContext as _;
    let (window, workspace) = cx.update(|cx| {
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(Default::default(), gpui_kit::size(px(1440.), px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| jnana::Workspace::new(window, cx))).expect("open the second window")
    });
    let ui = Ui { window: window.into(), workspace };
    cx.run_until_parked();
    let (ws, id) = (ui.workspace.clone(), profile().id);
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    ui
}

/// 8. The light theme: the same page, the tones from the light theme (a
/// waiting pointer's Warning, the selected row's Agent tint at 12 %).
#[cfg(unix)]
#[gpui_kit::test]
fn the_agent_page_draws_in_the_light_theme(cx: &mut TestAppContext) {
    use gpui_kit::component::ActiveTheme as _;
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let mut acx = cx.to_async();
    futures::executor::block_on(jnana::agents::ask_async_for_test(&terminal, "Go on?", &mut acx));
    let id = profile().id;
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, Entry { tag: Some("approved".into()), tab: Some(terminal.downgrade()), ..step(2, "mark the paid ones") }, cx)));
    cx.run_until_parked();
    let look = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, cx| {
            let theme = cx.theme().clone();
            (labels(w), theme.is_dark(), Tone::Warning.fg(cx) == theme.warning, Tone::Agent.tint(cx), Tone::Agent.fg(cx))
        })
    };
    ui.act(cx, |window, cx| jnana_ui::apply_theme_mode(jnana_db::ThemeMode::Dark, Some(window), cx));
    let (dark_labels, dark, dark_warning, dark_tint, dark_agent) = look(&ui, cx);
    ui.act(cx, |window, cx| jnana_ui::apply_theme_mode(jnana_db::ThemeMode::Light, Some(window), cx));
    let (light_labels, light_is_dark, light_warning, light_tint, light_agent) = look(&ui, cx);
    assert!(dark && !light_is_dark, "the window changed themes");
    assert!(dark_warning && light_warning, "Warning is each theme's own");
    assert!((dark_tint.a - dark_agent.a * 0.16).abs() < 0.01 && (light_tint.a - light_agent.a * 0.12).abs() < 0.01, "the tint's strength per theme: {dark_tint:?} {light_tint:?}");
    assert_eq!(dark_labels, light_labels, "the same page in both");
    assert!(light_labels.iter().any(|l| l.starts_with("Answer in ")) && light_labels.iter().any(|l| l.starts_with("You allowed it")), "the pointer and the stamp: {light_labels:?}");
}

/// 9. The user's own runs in an agent's terminal stay out of the agent's
/// log (they are in the results' Activity and the terminal); the agent's
/// steps there are in it.
#[cfg(unix)]
#[gpui_kit::test]
fn your_own_runs_in_an_agent_terminal_stay_out_of_its_log(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    let before = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).len());
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, Entry { tab: Some(terminal.downgrade()), ..step(1, "count today’s orders") }, cx);
            s.push(id, Entry { by: RunBy::You, title: "select count(*) from refunds".into(), tab: Some(terminal.downgrade()), block: Some(7), ..Entry::default() }, cx);
        });
    });
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert!(w.try_find(format!("agent-entry-{before}")).is_some(), "the agent's step");
        assert!(w.try_find(format!("agent-entry-{}", before + 1)).is_none(), "not your own run");
    });
}
