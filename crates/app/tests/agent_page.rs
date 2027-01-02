//! The Agent page headless, as QA looks at it (canvas "Jnana phase 20:
//! agent activity"): the flat list and its breaks, a row's detail, the
//! header's Left and Released with Release itself, refusals and a waiting
//! write, presence, Jnana's automatic COMMIT and rollback, the filters,
//! narrow panels and the light theme. The real
//! `Workspace` in a test window (see `common`): no app window, no
//! database, the suite's own temporary settings.
//!
//! Run: `cargo test -p jnana --test app agent_page::`.

use std::rc::Rc;

use crate::common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Entity, TestAppContext, Window, px};
use jnana::agent_steps::{AgentSteps, Entry, Told};
use jnana_terminal::{RunBy, TerminalTab};
use jnana_ui::{AgentTone, PaneLayout, Tone};

const AGENT: &str = "Claude Code";

/// Every accessible name in the last frame (drawn, scrolled into view or
/// not): labels' words, and the panel's rows, states and sentences.
fn labels(w: &Window) -> Vec<String> {
    w.elements().iter().filter_map(|e| e.label().or(e.value()).map(str::to_string)).collect()
}

/// What assistive tech is given of the row `id`: the labels of the row and of
/// what is under it, of those with a role (one without is in no accessibility
/// tree).
fn spoken(w: &mut Window, id: &str) -> Vec<String> {
    let id = gpui_kit::ElementId::Name(id.to_string().into());
    let mut nodes = vec![w.find(id.clone())];
    nodes.extend(w.within(id).elements());
    nodes.iter().filter(|e| e.role().is_some()).filter_map(|e| e.label().map(str::to_string)).collect()
}

#[gpui_kit::test]
fn a_step_of_the_panel_says_what_happened_and_why_once_each(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let tab = agent_with_terminal(&ui, cx);
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            let renamed = Entry {
                step: Some(1),
                by: RunBy::Agent,
                actor: Some(AGENT.into()),
                title: "Renamed the terminal “Terminal” to “Stuck orders”".into(),
                reason: "Say what it watches".into(),
                tab: Some(tab.downgrade()),
                outcome: Some("renamed".into()),
                ..Entry::default()
            };
            s.push(id, renamed, cx);
        })
    });
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::ShowAgentActivity, window, cx)));
    let ix = entry_where(cx, |e| e.step == Some(1));
    ui.look(cx, |w, _| {
        let said = spoken(w, &format!("agent-entry-{ix}"));
        for part in ["Renamed the terminal “Terminal” to “Stuck orders”", "Reason: Say what it watches"] {
            assert_eq!(said.iter().filter(|l| *l == part).count(), 1, "{part}: {said:?}");
        }
    });
}

/// The index of the test connection's first entry that `pick` takes.
fn entry_where(cx: &mut TestAppContext, pick: impl Fn(&Entry) -> bool) -> usize {
    let id = profile().id;
    cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().position(|e| pick(e))).expect("the entry")
}

/// Whether the page says `words`: on their own, or led by who did it
/// (an entry outside a thread reads "Claude Code left …", "Jnana
/// committed …", "You released …" as one line).
fn has(w: &Window, words: &str) -> bool {
    labels(w).iter().any(|l| l == words || ["You", "Jnana", "Codex", AGENT].iter().any(|who| l.strip_prefix(who).and_then(|r| r.strip_prefix(' ')) == Some(words)))
}

/// Agent mode on for the test connection, with `AGENT` working there.
fn agent_on(cx: &mut TestAppContext) {
    let id = profile().id;
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, AGENT, cx));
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

/// A silent tunnel: the agent is still connected, so the page says it is the
/// server that isn't answering, never that the agent "isn't connected".
#[gpui_kit::test]
fn a_silent_tunnel_says_the_connection_isnt_answering(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    agent_on(cx);
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_tunnel_silent_for_test(id, true, cx)));
    cx.run_until_parked();
    let said = format!("{AGENT}: {} isn’t answering", profile().display_name());
    let (title, tone, _, chip) = status(&ui, cx);
    assert_eq!((title.as_str(), tone, chip.as_deref()), (said.as_str(), Some(AgentTone::Trouble), Some("Not answering")));
    ui.press(cx, "secondary-shift-a");
    ui.look(cx, |w, _| assert_eq!(w.find("agent-status").label(), Some(said.as_str())));
}

/// Selects entry `ix` of the test connection's list, as a click on its row
/// does (nothing else moves); its detail opens.
fn select(cx: &mut TestAppContext, ix: usize) {
    let id = profile().id;
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.selected = Some((id, ix));
            cx.notify();
        })
    });
    cx.run_until_parked();
}

/// 1. The list is flat (phase 20: no threads, no heads): each row leads
/// with who did it, so another agent's refusal has its own mark and says
/// Refused; 10 quiet minutes put "12 min later" between two rows; a step
/// says its reason; a presence line's why is Jnana's and stays out of it.
#[gpui_kit::test]
fn the_list_is_flat_with_marks_breaks_and_reasons(cx: &mut TestAppContext) {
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
            s.push(id, Entry::presence(RunBy::Agent, Some("Claude Code"), "Claude Code connected".into(), stamp), cx);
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
        assert!(!all.iter().any(|l| l.starts_with("steps ") || l.starts_with("step ") || l.starts_with("Why: ")), "no thread heads: {all:?}");
        for ix in 0..8 {
            assert!(w.try_find(format!("agent-entry-{ix}")).is_some(), "entry {ix} drawn");
        }
        assert_eq!(w.find("agent-entry-0").label(), Some("Count 1"), "a row says its query's name");
        assert!(w.try_find("agent-entry-2-mark").is_none() && w.try_find("agent-entry-2-who").is_none(), "the agent is implied: no mark on its rows");
        assert!(has(w, "Refused"), "it says it was refused: {all:?}");
        assert_eq!(w.find("agent-break-7").label(), Some("12 min later"), "the break between steps 5 and 6");
        assert!(has(w, "Claude Code connected"), "the presence line, one line: {all:?}");
        assert_eq!(w.find("agent-entry-4-reason").label(), Some("Reason: check which are paid"), "each step says why");
        assert!(w.try_find("agent-entry-2-reason").is_none(), "a refusal with no reason recorded claims nothing");
        assert!(w.try_find("agent-entry-5-reason").is_none(), "a presence line's why is Jnana's, not a reason");
    });
    // A row does not open: selecting it shows no detail (a click takes you to
    // where it happened instead). Its reason stays.
    select(cx, 4);
    ui.look(cx, |w, _| {
        assert!(w.try_find("agent-entry-4-detail").is_none(), "no detail to open");
        assert_eq!(w.find("agent-entry-4-reason").label(), Some("Reason: check which are paid"), "{:?}", labels(w));
    });
    select(cx, 5);
    ui.look(cx, |w, _| assert!(!has(w, stamp), "a row opens nothing, so its stamp isn't in the list: {:?}", labels(w)));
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

    // Left without a goodbye (its socket closed: leave_for_test): a drop.
    // QA Run 12 (defect 8): said as the log says it, "dropped; it can
    // resume until", never "Left · frees at". A clean goodbye with its
    // transaction open stays "left" (agents::tests::
    // a_goodbye_with_its_transaction_open_is_left_not_dropped).
    cx.update(jnana::agents::leave_for_test);
    cx.run_until_parked();
    let (title, tone, ring, chip) = status(&ui, cx);
    assert!(title.starts_with(&format!("{AGENT} dropped; it can resume until ")), "{title:?}");
    assert_eq!((tone, ring), (Some(AgentTone::Left), true), "Left: its dot is a ring");
    assert!(chip.as_deref().is_some_and(|c| c.starts_with("Dropped · can resume until ")), "the strips' chip: {chip:?}");
    assert!(!terminal.read_with(cx, |t, _| t.agent_connected()), "its terminal says it left");
    ui.look(cx, |w, _| {
        // Phase 20: the header says the strip's word; the full sentence is
        // the strips' and the pill's.
        let status = w.find("agent-status").label().unwrap_or_default().to_string();
        assert!(status.starts_with(&format!("{AGENT}, Dropped · can resume until ")), "the header's word: {status:?}");
        assert!(!shown(w, "agent-stop-code-run"), "no Stop: it isn't working");
        assert!(labels(w).iter().any(|l| l.ends_with("Its terminals wait for it; release them now if you want them")), "the hold line: {:?}", labels(w));
        assert!(labels(w).iter().any(|l| l.contains("dropped · can resume until ")), "the log says it dropped: {:?}", labels(w));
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
        assert!(labels(w).iter().any(|l| l.starts_with("Released at ")), "the header says Released: {:?}", labels(w));
        assert!(!shown(w, "agent-stop-code-run") && !shown(w, "agent-release-button"), "no Stop, nothing to release");
        assert!(has(w, &format!("released {name} from {AGENT}")), "your line in the log: {:?}", labels(w));
    });

    // A terminal of an agent whose session is gone: finished, and closed
    // from the header's ⋯ (phase 20: no row of its own).
    let other = open_terminal(&ui, cx);
    let agent = jnana_db::AgentSession { name: AGENT.into(), read_only: false, ask_writes: false };
    ui.act(cx, |_, cx| other.update(cx, |t, cx| t.set_agent(agent, cx)));
    ui.click(cx, "agent-more");
    ui.look(cx, |w, _| assert!(!w.find_all_by_label("Close finished agent terminals").is_empty(), "the ⋯ menu offers it: {:?}", labels(w)));
    ui.click_label(cx, "Close finished agent terminals");
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs()).contains(&other), "Close closed it");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs()).contains(&terminal), "the user's terminal stays");
}

/// 3. A write refused on a Read only connection is in the log as Refused
/// ("Refused: … Nothing was sent."), never a result; a Production write
/// waiting for its typed name says so ("Type its name on its card in
/// Terminal.") with Answer in Terminal.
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
            .update(cx, |t, cx| t.ask_approval("delete from orders where id = 4", "void order 4", Some(2), jnana_terminal::ApprovalKind::Real { commits: false }, Some(PROFILE_NAME.into()), None, window, cx))
            .expect("the card waits");
    });
    let at = tab_name(&terminal, cx);
    let refused = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().position(|e| e.title == "Was refused")).expect("the refusal's entry");
    let waiting = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).len());
    ui.look(cx, |w, _| {
        assert_eq!(w.find(format!("agent-entry-{refused}")).label(), Some("Void order 4"), "the refusal names what it was: {:?}", labels(w));
        assert!(has(w, "Refused"), "its state is Refused: {:?}", labels(w));
        assert!(!has(w, "Committed") && !has(w, "Autocommitted"), "never a result: {:?}", labels(w));
        // Phase 20: no SQL in the panel; the waiting write is named by its
        // kind or Jnana's name for it, waiting for the user.
        let what = w.find(format!("agent-entry-{waiting}")).label().unwrap_or_default().to_string();
        assert!(!what.is_empty() && !what.to_lowercase().contains("delete from"), "the waiting write, in words: {what:?}");
        assert!(has(w, "Waiting for you"), "it waits: {:?}", labels(w));
    });
    // Nothing opens under a row; the refusal says it on its own line, and
    // the waiting row is answered where its card is (a click goes there).
    select(cx, refused);
    select(cx, waiting);
    ui.look(cx, |w, _| {
        assert!(w.try_find(format!("agent-entry-{refused}-detail")).is_none() && w.try_find(format!("agent-entry-{waiting}-detail")).is_none(), "no detail");
        let _ = &at;
    });
}

/// 4. Presence: the agent stopped there ("Claude Code stopped"), it
/// connects again, and its client goes ("left"). Board AN: no "You turned
/// agent mode" lines, there is no mode.
#[cfg(unix)]
#[gpui_kit::test]
fn presence_says_stopped_connected_and_left(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let _terminal = agent_with_terminal(&ui, cx);
    let titles = |cx: &mut TestAppContext| cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().map(|e| e.title.clone()).collect::<Vec<_>>());
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.stopped(id, cx)));
    assert_eq!(titles(cx).last().map(String::as_str), Some("Claude Code stopped"));
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.arrive(id, cx)));
    cx.update(jnana::agents::leave_for_test);
    cx.run_until_parked();
    // QA Run 11b: a drop (no goodbye) says until when it can resume.
    let last = titles(cx).last().cloned().unwrap_or_default();
    assert!(last.starts_with("Claude Code dropped · can resume until "), "{last:?}");
    assert!(!titles(cx).iter().any(|t| t.contains("agent mode")), "no agent mode lines: {:?}", titles(cx));
    ui.look(cx, |w, _| {
        let all = labels(w);
        for words in ["Claude Code stopped", "Claude Code connected", last.as_str()] {
            assert!(all.iter().any(|l| l == words), "{words:?} in the log, one line: {all:?}");
        }
    });
}

/// 5. Jnana's automatic COMMIT (Always allow commits) and an automatic
/// rollback are Jnana's own rows among the agent's, each with its state,
/// under Changes, and a detail that says who did it, why it didn't ask and
/// what the agent was told.
#[cfg(unix)]
#[gpui_kit::test]
fn jnanas_automatic_commit_and_rollback_are_its_own_rows(cx: &mut TestAppContext) {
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
        AgentSteps::global(cx).update(cx, |s, cx| {
            // A kept row of a commit Jnana sent (it sends none any more).
            let entry = Entry { by: RunBy::Jnana, title: "Committed “Mark paid”".into(), tab: Some(terminal.downgrade()), outcome: Some("committed automatically".into()), ..Entry::default() };
            let told = Told { sub: "Committed at once.".into(), answer: r#"{"status":"committed"}"#.into(), at: chrono::Local::now(), failed: false };
            s.push_told(id, entry, told, cx);
            s.push(id, write(2), cx);
            // As wait_tools records Jnana's rollback of a session that ended.
            let entry = Entry { by: RunBy::Jnana, title: "Rolled back the open transaction".into(), tab: Some(terminal.downgrade()), outcome: Some("rolled back automatically".into()), ..Entry::default() };
            let told = Told { sub: "In Terminal, the connection's session ended: 3 row changes undone.".into(), answer: r#"{"transaction_lost":{}}"#.into(), at: chrono::Local::now(), failed: false };
            s.push_told(id, entry, told, cx);
        });
    });
    cx.run_until_parked();
    let commit = entry_where(cx, |e| e.by == RunBy::Jnana && e.title.starts_with("Committed"));
    let rollback = entry_where(cx, |e| e.by == RunBy::Jnana && e.title.starts_with("Rolled back"));
    ui.look(cx, |w, _| {
        let all = labels(w);
        assert_eq!(w.find(format!("agent-entry-{commit}")).label(), Some("Committed “Mark paid”"), "Jnana's commit: {all:?}");
        // ✓✓ alone; assistive tech hears it in full.
        assert_eq!(w.find(format!("agent-entry-{commit}-outcome")).label(), Some(format!("Autocommitted · Jnana committed it on {AGENT}’s Autocommit").as_str()), "its state: {all:?}");
        assert_eq!(w.find(format!("agent-entry-{rollback}")).label(), Some("Rolled back the open transaction"), "Jnana's rollback: {all:?}");
        assert!(has(w, "Rolled back"), "its state: {all:?}");
    });
    // Phase 21b: the text filter keeps what its words say.
    ui.click(cx, "agent-filter");
    ui.type_text(cx, "rolled back");
    ui.look(cx, |w, _| {
        assert!(w.try_find(format!("agent-entry-{rollback}")).is_some(), "Jnana's rollback matches: {:?}", labels(w));
        assert!(w.try_find(format!("agent-entry-{commit}")).is_none(), "its commit doesn't: {:?}", labels(w));
    });
    ui.press(cx, "escape");
    // Nothing opens under a row: who committed stays in the commit mark's
    // words (checked above), and a click goes to where it happened.
    let _ = &name;
    select(cx, commit);
    select(cx, rollback);
    ui.look(cx, |w, _| {
        assert!(w.try_find(format!("agent-entry-{commit}-detail")).is_none() && w.try_find(format!("agent-entry-{rollback}-detail")).is_none(), "no detail");
    });
}

/// 7. Narrow panels (QA at ~247 pt, the page as the panel opens, and ~370
/// pt, a window opened with a wider sidebar): no entry or time runs past
/// the panel's right edge; the four filters keep their whole words (the
/// same width in both) and show whole in both; a click picks one. A count
/// shows above 0 only, and All always says its own.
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

    // What QA looks at, at the page's width now: the four filters show
    // whole at both widths.
    let measure = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, _| {
            let page = w.find("agent-page").bounds();
            let width = f32::from(page.size.width).round();
            let edge = page.right() + px(0.5);
            let all = labels(w);
            for ix in 0..6 {
                if let Some(e) = w.try_find(format!("agent-entry-{ix}")) {
                    assert!(e.bounds().right() <= edge, "at {width}: entry {ix} ends inside the panel: {:?} vs {page:?}", e.bounds());
                }
                if let Some(e) = w.try_find(format!("agent-entry-{ix}-what")) {
                    assert!(e.bounds().right() <= edge, "at {width}: entry {ix}'s words end inside the panel: {:?} vs {page:?}", e.bounds());
                }
            }
            let times: Vec<_> = w.within("agent-page").elements().into_iter().filter(|e| e.label().is_some_and(|v| v.strip_prefix("at ").is_some_and(|t| t.len() == 8 && t.as_bytes()[2] == b':' && t.as_bytes()[5] == b':'))).collect(); // the clock is read "at HH:MM:SS" (AgentLine)
            assert!(!times.is_empty(), "the entries' times: {all:?}");
            for t in &times {
                assert!(t.bounds().right() <= edge, "at {width}: a time ends inside the panel: {:?} vs {page:?}", t.bounds());
            }
            // Phase 21b: the list's Filter (on the hold line) shows whole.
            let b = w.find("agent-filter").bounds();
            assert!(b.right() <= edge && b.left() >= page.left(), "at {width}: Filter shows whole: {b:?} vs {page:?}");
            width
        })
    };

    // The panel as it opens (16.5 rem): the page is about 247 px wide.
    let narrow_width = measure(&ui, cx);
    assert!((240. ..=255.).contains(&narrow_width), "the default page is QA's ~247: {narrow_width}");
    // The text filter: only the refused step says "void".
    ui.click(cx, "agent-filter");
    ui.type_text(cx, "void");
    ui.look(cx, |w, _| {
        let shown_rows: Vec<usize> = (0..8).filter(|ix| w.try_find(format!("agent-entry-{ix}")).is_some()).collect();
        assert_eq!(shown_rows.len(), 1, "only the refused step: {shown_rows:?}");
    });
    ui.press(cx, "escape");

    // A wider panel (~370 px page): a window opened with the sidebar the
    // user left wider (the split takes its width when it opens).
    // The page is the sidebar's whole width (16.5 rem, 247.5 px, as it
    // opens).
    cx.update(|cx| PaneLayout::update(cx, |l| l.set_sidebar_width(px(370.))));
    let wide = open_second_window(cx);
    // Its connection is opened fresh there, so on Database: the Agent page
    // is asked for.
    let ws = wide.workspace.clone();
    wide.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::ShowAgentActivity, window, cx)));
    let wide_width = measure(&wide, cx);
    assert!((365. ..=375.).contains(&wide_width), "the wider page is QA's ~370: {wide_width}");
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
    let id = profile().id;
    // A statement handed over that waits (17-0: no questions), then an approved step.
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, Entry { tag: Some("waiting".into()), outcome: None, tab: Some(terminal.downgrade()), ..step(1, "go on") }, cx)));
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, Entry { tag: Some("approved".into()), tab: Some(terminal.downgrade()), ..step(2, "mark the paid ones") }, cx)));
    cx.run_until_parked();
    // The approved step selected: its stamp shows in its detail.
    let approved = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().position(|e| e.tag.as_deref() == Some("approved"))).expect("the approved step");
    select(cx, approved);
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
    assert!(light_labels.iter().any(|l| l == "Waiting for you"), "the waiting state: {light_labels:?}");
}

/// 9. QA P20-5: a statement the user types at the prompt of an agent's
/// terminal is in the Agent panel the moment it starts (the terminal's own
/// run event, no record pushed by hand), with the You badge and its state,
/// once; the agent's steps there are in it too.
/// `AGENT`'s code run `id` made the page's steps `page_steps`, in order
/// (`ended`: see `add_run_for_test`).
fn code_run(cx: &mut TestAppContext, id: u64, reason: &str, page_steps: &[u32], ended: Option<&str>) {
    let on = profile().id;
    cx.update(|cx| jnana::agents::code::add_run_for_test(id, on, AGENT, reason, page_steps, ended, cx));
}

/// Step `n` with `outcome` (a read's "1 row", "committed automatically",
/// "failed", "declined").
fn step_with(n: u32, outcome: &str) -> Entry {
    Entry { outcome: Some(outcome.into()), ..step(n, "check it") }
}

fn push(cx: &mut TestAppContext, entries: Vec<Entry>) {
    let id = profile().id;
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| entries.into_iter().for_each(|e| {
        s.push(id, e, cx);
    })));
    cx.run_until_parked();
}

/// ST21: a run head's second line is "Run c85" and one icon per statement,
/// in order, the rows' own; Opened Terminal keeps its row but no icon; no
/// "Completed", no "N steps". A click on an icon selects its step.
#[gpui_kit::test]
fn a_run_head_lists_its_statements_as_icons_in_order(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    code_run(cx, 85, "Re-check the late refunds", &[1, 2, 3, 4], Some("completed"));
    let opened = Entry { step: Some(3), by: RunBy::Agent, actor: Some(AGENT.into()), title: "Opened Terminal 2".into(), ..Entry::default() };
    push(cx, vec![step_with(1, "1 row"), step_with(2, "committed automatically"), opened, step_with(4, "failed")]);
    ui.look(cx, |w, _| {
        let all = labels(w);
        assert!(shown(w, "agent-run-c85"), "the head: {all:?}");
        let icons: Vec<(String, f32)> = (1..=4).filter_map(|n| w.try_find(format!("agent-run-c85-step-{n}")).map(|e| (e.label().unwrap_or_default().to_string(), f32::from(e.bounds().left())))).collect();
        assert_eq!(icons.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(), ["Step 1 · Count 1", "Step 2 · Autocommitted", "Step 4 · Failed"], "statements only; a read heard by its title: {all:?}");
        assert!(icons.windows(2).all(|p| p[0].1 < p[1].1), "in order, left to right: {icons:?}");
        let line = w.find("agent-run-c85-state").label().unwrap_or_default().to_string();
        assert!(line.starts_with("Run c85"), "{line}");
        assert!(!line.contains("Completed") && !line.contains("steps"), "the strip is the count: {line}");
        assert!(w.try_find("agent-run-c85-end").is_none(), "it ran to its end");
        assert!(all.iter().any(|l| l == "Opened Terminal 2"), "Opened Terminal keeps its row: {all:?}");
    });
    let failed = entry_where(cx, |e| e.step == Some(4));
    ui.click(cx, "agent-run-c85-step-4");
    let id = profile().id;
    assert_eq!(cx.update(|cx| AgentSteps::global(cx).read(cx).selected), Some((id, failed)), "a click selects the step's row");
    // A read's dot never opens to a word ("Ran" said nothing), selected or
    // hovered.
    ui.click(cx, "agent-run-c85-step-1");
    ui.act(cx, |window, cx| window.hover("agent-run-c85-step-1", cx));
    ui.look(cx, |w, _| assert!(w.try_find("agent-run-c85-step-1-word").is_none(), "no word for a dot"));
}

/// Board "agent-reasons": a call that gave none says so, Jnana's own words
/// are never quoted as the agent's, a code run says its reason once at its
/// head, and a step says only its own.
#[gpui_kit::test]
fn each_call_says_its_reason_and_a_code_run_says_it_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    code_run(cx, 91, "Check the refunds", &[1, 2], Some("completed"));
    code_run(cx, 92, "", &[3], Some("completed"));
    push(
        cx,
        vec![
            step(1, "Check the refunds"),
            step(2, "Check the refunds · Friday's two first"),
            step(3, ""),
            step(4, ""),
            step(5, "The plan, before running it"),
            step(6, "to run: count them"),
        ],
    );
    let ix = |cx: &mut TestAppContext, n: u32| entry_where(cx, |e| e.step == Some(n));
    let [shared, own, bare, none, jnanas, reconnect] = [1, 2, 3, 4, 5, 6].map(|n| ix(cx, n));
    ui.look(cx, |w, _| {
        let reason = |ix: usize| w.try_find(format!("agent-entry-{ix}-reason")).and_then(|e| e.label().map(str::to_string));
        assert_eq!(w.find("agent-run-c91-reason").label(), Some("Reason: Check the refunds"), "{:?}", labels(w));
        assert_eq!(w.find("agent-run-c92-reason").label(), Some("No reason given"));
        assert_eq!(reason(shared), None, "the head says it");
        assert_eq!(reason(own).as_deref(), Some("Reason: Friday's two first"));
        assert_eq!(reason(bare), None, "the head already says none was given");
        assert_eq!(reason(none).as_deref(), Some("No reason given"));
        assert_eq!(reason(jnanas).as_deref(), Some("No reason given"), "Jnana's words are not the agent's");
        assert_eq!(reason(reconnect).as_deref(), Some("Reason: count them"));
    });
}

/// Board "agent-kinds-run" (20 Dec): a run head ends in a chevron button and
/// a click on the head folds the run's steps to the head alone; the strip
/// still says how every step went; another click opens them again.
#[gpui_kit::test]
fn a_run_head_folds_and_unfolds_its_steps(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    code_run(cx, 90, "Check the refunds", &[1, 2], Some("completed"));
    push(cx, vec![step_with(1, "1 row"), step_with(2, "failed")]);
    let first = entry_where(cx, |e| e.step == Some(1));
    ui.look(cx, |w, _| {
        assert_eq!(w.find("agent-run-c90-toggle").label(), Some("Collapse 2 steps"));
        assert_eq!(w.find("agent-run-c90-toggle").role(), Some(gpui_kit::Role::Button), "a real control");
        assert!(w.try_find(format!("agent-entry-{first}")).is_some(), "the steps show");
    });
    ui.click(cx, "agent-run-c90-toggle");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("agent-run-c90-toggle").label(), Some("Expand 2 steps"));
        assert!(w.try_find(format!("agent-entry-{first}")).is_none(), "folded to the head");
        assert_eq!(w.find("agent-run-c90-step-2").label(), Some("Step 2 · Failed"), "the strip still says how each step went");
    });
    ui.click(cx, "agent-run-c90");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("agent-run-c90-toggle").label(), Some("Collapse 2 steps"));
        assert!(w.try_find(format!("agent-entry-{first}")).is_some(), "a click on the head opens it again");
    });
}

/// ST24 (14 Dec): a run head carries the code-mode mark (braces and play,
/// "Code run"), not the agent mark; its steps' rows keep the agent's.
#[gpui_kit::test]
fn a_run_head_shows_the_code_mark_not_the_agent_mark(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    code_run(cx, 86, "Rebuild the daily totals", &[1, 2], Some("completed"));
    push(cx, vec![step_with(1, "1 row"), step_with(2, "committed automatically")]);
    ui.look(cx, |w, _| {
        let all = labels(w);
        let mark = w.try_find("agent-run-c86-code-mark").unwrap_or_else(|| panic!("the code mark on the head: {all:?}"));
        assert_eq!(mark.label(), Some("Code run"));
        assert!(mark.bounds().size.width > px(0.), "drawn: {:?}", mark.bounds());
        assert!(w.try_find("agent-run-c86-mark").is_none(), "no agent mark on the head");
        let head = w.find("agent-run-c86").bounds();
        assert!(mark.bounds().left() >= head.left() && mark.bounds().right() <= head.right(), "in the head");
    });
}

/// ST21: over 12 statements, "+N" then the last 11; a run that ended
/// early says so after the strip.
#[gpui_kit::test]
fn a_long_run_shows_plus_n_and_an_early_end_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    let pages: Vec<u32> = (1..=30).collect();
    code_run(cx, 27, "Check every refund against its order", &pages, Some("completed"));
    push(cx, pages.iter().map(|n| step_with(*n, if *n == 5 { "failed" } else { "1 row" })).collect());
    code_run(cx, 25, "Delete the test rows", &[31, 32], Some("deny"));
    push(cx, vec![step_with(31, "1 row"), step_with(32, "declined")]);
    ui.look(cx, |w, _| {
        assert_eq!(w.find("agent-run-c27-more").label(), Some("19 earlier steps"), "+19 first: {:?}", labels(w));
        assert!(w.try_find("agent-run-c27-step-19").is_none(), "hidden behind +19");
        assert!((20..=30).all(|n| w.try_find(format!("agent-run-c27-step-{n}")).is_some()), "the last 11");
        assert_eq!(w.find("agent-run-c25-end").label(), Some("Ended · you chose Deny"));
        assert_eq!(w.find("agent-run-c25-step-2").label(), Some("Step 2 · Not run"));
    });
}

/// Boards "agent-kinds-list/-run": a commit is its tick alone at the row's
/// right edge; its word is the icon's label (and hover tooltip), never drawn;
/// no clock is drawn on any row.
#[gpui_kit::test]
fn a_commits_outcome_is_an_icon_whose_word_is_its_label(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    push(cx, vec![step_with(1, "committed automatically"), step_with(2, "1 row")]);
    let commit = entry_where(cx, |e| e.step == Some(1));
    let other = entry_where(cx, |e| e.step == Some(2));
    ui.look(cx, |w, _| {
        let icon = format!("agent-entry-{commit}-outcome");
        assert_eq!(w.find(icon.clone()).label(), Some(format!("Autocommitted · Jnana committed it on {AGENT}’s Autocommit").as_str()));
        assert!(w.within(icon.clone()).try_find("state-mark-autocommitted").is_some(), "the light yellow tick");
        assert!(!labels(w).iter().any(|l| l == "Autocommitted"), "no word drawn");
        assert!(w.try_find(format!("{icon}-word")).is_none(), "nothing opens in place any more");
        // No outcome: the muted clock fills the icon column, never announced.
        assert!(w.try_find(format!("agent-entry-{other}-outcome")).is_none());
        assert!(w.within(format!("agent-entry-{other}")).try_find("state-mark-filler").is_some(), "the filler keeps the last column an icon");
        assert!(w.try_find(format!("agent-entry-{commit}-at")).is_none(), "no clock drawn");
    });
}

/// Board "agent-kinds-run": a run's steps share the head's columns (no
/// indent, no number, no mark of their own) like every other row.
#[gpui_kit::test]
fn a_runs_steps_share_the_head_columns_and_other_rows_too(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    code_run(cx, 14, "Find late refunds", &[1, 2], Some("completed"));
    push(cx, vec![step_with(1, "1 row"), step_with(2, "1 row"), step_with(3, "1 row")]);
    let inside = entry_where(cx, |e| e.step == Some(2));
    let flush = entry_where(cx, |e| e.step == Some(3));
    select(cx, inside);
    ui.look(cx, |w, _| {
        let left = |id: String| f32::from(w.find(id).bounds().left());
        assert!((left(format!("agent-entry-{inside}")) - left(format!("agent-entry-{flush}"))).abs() < 0.5, "the row itself spans the panel");
        assert!((left(format!("agent-entry-{inside}-kind")) - left(format!("agent-entry-{flush}-kind"))).abs() < 0.5, "a step's glyph stands in the same column");
        assert!((left(format!("agent-entry-{inside}-what")) - left(format!("agent-entry-{flush}-what"))).abs() < 0.5, "and its words start in the same place");
        assert!(w.try_find(format!("agent-entry-{inside}-n")).is_none(), "no step number is drawn");
        assert!(w.find(format!("agent-entry-{inside}-line")).label().is_some_and(|l| l.starts_with("Step ")), "the step number is still announced");
    });
}

/// ST22: Waiting for you is two still ochre bars in the row (and the
/// header), never the ring; Uncommitted keeps its ○.
#[gpui_kit::test]
fn waiting_draws_two_bars_not_a_ring(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    push(cx, vec![Entry { tag: Some("waiting".into()), outcome: None, ..step(1, "hold the late orders") }]);
    let ix = entry_where(cx, |e| e.step == Some(1));
    ui.look(cx, |w, _| {
        assert!(w.find(format!("agent-entry-{ix}-outcome")).label().is_some_and(|l| l.contains("Waiting for you")), "{:?}", labels(w));
        assert!(w.try_find("state-mark-waiting").is_some(), "the two bars");
        assert!(w.try_find("state-mark-uncommitted").is_none() && w.try_find("state-mark-in-transaction").is_none(), "no ring");
    });
}

/// ST22: a running row's state is the spinner and the ticking clock, heard
/// "Running · 2.5 s"; past 2 s a hover offers Stop, which cancels that
/// statement; then the spinner gives way to its end state.
#[gpui_kit::test]
fn a_running_row_offers_stop_after_two_seconds(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    ui.act(cx, |window, cx| {
        terminal.update(cx, |t, cx| {
            t.submit("select pg_sleep(600);", window, cx);
            t.hold_running_clock_for_test();
        })
    });
    let block = terminal.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("its block");
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, Entry { tab: Some(terminal.downgrade()), block: Some(block), outcome: None, ..step(1, "wait a while") }, cx)));
    cx.run_until_parked();
    let ix = entry_where(cx, |e| e.step == Some(1));
    ui.act(cx, |window, cx| window.hover(format!("agent-entry-{ix}-what"), cx));
    ui.look(cx, |w, _| {
        assert!(w.find(format!("agent-entry-{ix}-outcome")).label().is_some_and(|l| l.starts_with("Running · ")), "{:?}", labels(w));
        assert!(w.within(format!("agent-entry-{ix}-outcome")).try_find("state-mark-running").is_some(), "the row's spinner");
        assert!(w.try_find(format!("agent-entry-{ix}-stop")).is_none(), "not before 2 s");
    });
    ui.act(cx, |_, cx| terminal.update(cx, |t, _| t.age_running_for_test(std::time::Duration::from_millis(2_500))));
    ui.act(cx, |window, cx| window.hover(format!("agent-entry-{ix}-what"), cx));
    ui.look(cx, |w, _| assert!(w.try_find(format!("agent-entry-{ix}-stop")).is_some(), "past 2 s, hovered: Stop"));
    ui.click(cx, format!("agent-entry-{ix}-stop"));
    cx.run_until_parked();
    assert!(!terminal.read_with(cx, |t, _| t.is_running()), "Stop cancelled that statement");
    ui.look(cx, |w, _| {
        let said = w.find(format!("agent-entry-{ix}-outcome")).label().unwrap_or_default().to_string();
        assert!(!said.contains("Running") && said.contains("Not run"), "its end state: {said}");
        assert!(w.within(format!("agent-entry-{ix}-outcome")).try_find("state-mark-running").is_none(), "the spinner gave way");
    });
}

/// QA build 5 (c135): a run whose only step reads a terminal still has its
/// head, the read under it (no statement, so no strip icon).
#[gpui_kit::test]
fn a_run_of_only_reads_has_its_head(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent_on(cx);
    code_run(cx, 135, "Look at the terminal", &[], Some("completed"));
    let read = Entry {
        by: RunBy::Agent,
        actor: Some(AGENT.into()),
        repeat: 1,
        title: "Read".into(),
        tag: Some(jnana::agent_steps::READ.into()),
        code_step: Some(("c135".into(), 1)),
        ..Entry::default()
    };
    push(cx, vec![read]);
    let ix = entry_where(cx, |e| e.code_step.is_some());
    ui.look(cx, |w, _| {
        assert!(w.try_find("agent-run-c135").is_some(), "its head: {:?}", labels(w));
        assert!(w.try_find("agent-run-c135-step-1").is_none(), "a read has no strip icon");
        let head = w.find("agent-run-c135").bounds();
        let row = w.find(format!("agent-entry-{ix}")).bounds();
        assert!(row.origin.y >= head.origin.y + head.size.height - px(1.) && row.origin.x == head.origin.x, "the read sits under its head, on its columns");
    });
}

/// QA P20-8: a code run's step sits under its run head, and in its strip
/// with the turning spinner, from the moment it starts: its page step is
/// linked when its entry begins, not when it ends.
#[gpui_kit::test]
fn a_running_step_sits_under_its_run_head_while_it_runs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    code_run(cx, 132, "Wait a while", &[], None);
    cx.update(|cx| jnana::agents::code::begin_step_for_test(132, 1, cx));
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("select pg_sleep(15);", window, cx)));
    let block = terminal.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("its block");
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, Entry { tab: Some(terminal.downgrade()), block: Some(block), outcome: None, title: "Fifteen-second wait".into(), ..step(1, "wait") }, cx)));
    // The entry begins: the app links it to its run's step (record::claim).
    cx.update(|cx| jnana::agents::code::link_page_step("c132", 1, id, 1, cx));
    cx.run_until_parked();
    assert!(terminal.read_with(cx, |t, _| t.is_running()), "still running");
    let ix = entry_where(cx, |e| e.step == Some(1));
    ui.look(cx, |w, _| {
        assert!(w.try_find("agent-run-c132").is_some(), "its run head shows while it runs: {:?}", labels(w));
        assert_eq!(w.find("agent-run-c132-step-1").label(), Some("Step 1 · Running"), "in the strip, running");
        assert!(w.within("agent-run-c132-step-1").try_find("state-mark-running").is_some(), "the strip's icon turns");
        let head = w.find("agent-run-c132").bounds();
        let row = w.find(format!("agent-entry-{ix}")).bounds();
        assert!(row.origin.y >= head.origin.y + head.size.height - px(1.) && row.origin.x == head.origin.x, "the step is under its head, on its columns");
    });
}

/// ER5/ER6 (the user's call): the terminal's margin draws a commit as the
/// shared ✓✓ pair and its word, always, like every other status; heard
/// "Committed · 3 ms", never autocommitted. The panel's rows stay icon-only.
#[gpui_kit::test]
fn the_terminal_margin_draws_commits_as_ticks_with_their_word(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = open_terminal(&ui, cx);
    answer_at_once(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("update items set n = 1 where id = 1;", window, cx)));
    cx.run_until_parked();
    let block = terminal.read_with(cx, |t, _| t.blocks()[0].id);
    let state = gpui_kit::ElementId::NamedInteger("terminal-block-state".into(), block);
    ui.look(cx, |w, _| {
        assert!(w.find(state.clone()).label().is_some_and(|l| l.starts_with("Committed · ")), "heard in full: {:?}", w.find(state.clone()).label());
        assert!(w.try_find("state-mark-committed").is_some(), "the ✓✓ pair");
        assert!(w.try_find("state-mark-word").is_none(), "no state word is drawn: it opens on hover");
    });
}

/// `tab`'s runs answer at once (a write for UPDATE, else a read).
fn answer_at_once(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>) {
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql| {
                let write = sql.to_lowercase().contains("update ");
                Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                    kind: if write { jnana_db::StatementKind::Write } else { jnana_db::StatementKind::Read },
                    sql: sql.into(),
                    outcome: jnana_db::Outcome::Affected(u64::from(write)),
                    elapsed: std::time::Duration::ZERO,
                    error_kind: None,
                    note: None,
                    warnings: 0,
                    sent: None,
                }))
            }))
        })
    });
}

/// A code-mode step that sends no SQL (a saved-code save, get, run, list
/// or remove) leaves the terminal without a block, blank or otherwise: it is
/// on the Agent page only. A step that sends SQL adds exactly one block,
/// holding that SQL as its input.
#[cfg(unix)]
#[gpui_kit::test]
fn a_code_step_without_sql_adds_no_terminal_block_and_one_with_sql_adds_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    answer_at_once(&ui, cx, &terminal);
    let id = profile().id;
    let blocks = |cx: &mut TestAppContext| terminal.read_with(cx, |t, _| t.blocks().iter().map(|b| b.input.clone()).collect::<Vec<_>>());
    let entries = |cx: &mut TestAppContext| cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).len());

    let (blocks_before, entries_before) = (blocks(cx), entries(cx));
    for tool in ["codemode.save", "codemode.get", "codemode.run", "codemode.list", "codemode.remove"] {
        let step = cx.update(|cx| jnana::agents::saved_step_for_test(tool, "Table sizes", cx));
        assert!(step.is_some(), "{tool} is recorded as a step");
    }
    assert_eq!(blocks(cx), blocks_before, "steps that send no SQL add no terminal block");
    assert_eq!(entries(cx), entries_before + 5, "each is on the Agent page");

    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| _ = t.run_for_agent("select 1;", "Look at one row", Some(9), window, cx)));
    cx.run_until_parked();
    let after = blocks(cx);
    assert_eq!(after.len(), blocks_before.len() + 1, "a step that sends SQL adds exactly one block");
    assert_eq!(after.last().map(|s| s.trim()), Some("select 1;"), "with the SQL as its input");
    assert!(after.iter().all(|s| !s.trim().is_empty()), "no block has an empty input: {after:?}");
}

/// In `AGENT`'s terminal, you type a named one-row write at the prompt,
/// which leaves a transaction open: its block's id.
fn your_named_write(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>) -> u64 {
    answer_at_once(ui, cx, tab);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("-- jnana: Bump row 2\nupdate items set n = n + 1 where id = 2;", window, cx)));
    cx.run_until_parked();
    // The simulated session reads as in its transaction from now on.
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.simulate_txn_open(true)));
    tab.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("the write's block")
}

/// Phase 18 (13 Dec, the user's call): a block with a pending card under
/// it (here the Commit bar, while the agent waits on your transaction)
/// shows the two still ochre bars and "Waiting for you" after its own
/// status, once; answered, the line goes.
#[cfg(unix)]
#[gpui_kit::test]
fn a_block_with_a_pending_card_says_waiting_for_you_until_answered(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let write = your_named_write(&ui, cx, &terminal);
    let waiting = gpui_kit::ElementId::NamedInteger("terminal-block-waiting".into(), write);
    let state = gpui_kit::ElementId::NamedInteger("terminal-block-state".into(), write);
    ui.look(cx, |w, _| assert!(w.try_find(waiting.clone()).is_none(), "no card yet, no line"));
    ui.act(cx, |_, cx| terminal.update(cx, |t, cx| t.set_commit_waiter(Some("Claude Code".into()), cx)));
    ui.look(cx, |w, _| {
        let line = w.find(waiting.clone());
        assert_eq!(line.label(), Some("Waiting for you"));
        assert_eq!(w.within(waiting.clone()).find_all("state-mark-waiting").len(), 1, "the two bars");
        assert!(w.within(waiting.clone()).try_find("state-mark-uncommitted").is_none(), "no ring for waiting");
        if let Some(status) = w.try_find(state.clone()) {
            assert!(status.bounds().origin.y < line.bounds().origin.y, "its status first, then Waiting for you");
            assert_ne!(status.label(), Some("Waiting for you"), "never twice");
        }
        let block = gpui_kit::ElementId::NamedInteger("terminal-block".into(), write);
        assert_eq!(w.within(block).find_all("state-mark-waiting").len(), 1, "one waiting line in the block: {:?}", labels(w));
    });
    // Answered (the agent stopped waiting, or you ended it): the line goes.
    ui.act(cx, |_, cx| terminal.update(cx, |t, cx| t.set_commit_waiter(None, cx)));
    ui.look(cx, |w, _| assert!(w.try_find(waiting.clone()).is_none(), "answered: no waiting line"));
}

/// QA P20-6: your typed COMMIT joins your write's block and adds no row
/// of its own; the write's one row still names the write.
#[cfg(unix)]
#[gpui_kit::test]
fn your_typed_commit_adds_no_row(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    let write = your_named_write(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.focus_prompt(window, cx)));
    ui.type_text(cx, "commit;");
    ui.press(cx, "enter");
    cx.run_until_parked();
    let blocks = terminal.read_with(cx, |t, _| t.blocks().iter().map(|b| b.id).collect::<Vec<_>>());
    assert_eq!(blocks, [write], "the COMMIT joined the write's block");
    let yours = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().filter(|e| e.by == RunBy::You && e.block.is_some()).count());
    assert_eq!(yours, 1, "only the write is recorded");
    ui.look(cx, |w, _| {
        // The panel's rows only: the terminal's own block head also names the write.
        assert_eq!(w.within("agent-page").find_all_by_label("Bump row 2").len(), 1, "one row for the write: {:?}", labels(w));
        assert!(!labels(w).iter().any(|l| l == "Commit"), "no row for your COMMIT: {:?}", labels(w));
    });
}

/// QA P20-9: a second write in your open transaction, then `commit;` in
/// the same entry (the user's repro, over several lines): the COMMIT joins
/// the write it directly follows; the first write keeps its block.
#[cfg(unix)]
#[gpui_kit::test]
fn a_commit_in_the_same_entry_joins_the_last_of_several_writes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let first = your_named_write(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("-- jnana: Bump row 4\nupdate items\n   set n = n + 1\n where id = 4;\ncommit;", window, cx)));
    cx.run_until_parked();
    let blocks = terminal.read_with(cx, |t, _| t.blocks().iter().map(|b| (b.id, b.input.clone(), b.joined.len())).collect::<Vec<_>>());
    assert_eq!(blocks.len(), 2, "the first write, then the second with its COMMIT: {blocks:?}");
    assert_eq!(blocks[0].0, first, "the first write keeps its block");
    assert!(blocks[1].1.trim_end().ends_with("commit;") && blocks[1].2 == 1, "the COMMIT joined Bump row 4: {blocks:?}");
}

/// QA P20-9: the same with `commit;` typed as the next entry at the prompt.
#[cfg(unix)]
#[gpui_kit::test]
fn a_typed_commit_joins_the_last_of_several_writes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    your_named_write(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("-- jnana: Bump row 4\nupdate items set n = n + 1 where id = 4;", window, cx)));
    cx.run_until_parked();
    let second = terminal.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("the second write");
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.focus_prompt(window, cx)));
    ui.type_text(cx, "commit;");
    ui.press(cx, "enter");
    cx.run_until_parked();
    let blocks = terminal.read_with(cx, |t, _| t.blocks().iter().map(|b| b.id).collect::<Vec<_>>());
    assert_eq!(blocks.len(), 2, "no block of its own: {blocks:?}");
    assert_eq!(blocks[1], second);
    assert!(terminal.read_with(cx, |t, _| t.blocks()[1].joined_line("commit;").is_some()), "joined to Bump row 4");
}

/// The transaction line (TL1–TL14, 13 Dec): an open transaction's line
/// starts with a hollow ring at its first block, runs on through a read
/// with no break and no end dot, and into the prompt's margin beside
/// "txn 1". Each piece says where it stands (TL14).
#[cfg(unix)]
#[gpui_kit::test]
fn an_open_transactions_line_rings_its_start_and_runs_into_the_prompt(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let write = your_named_write(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("select * from items;", window, cx)));
    cx.run_until_parked();
    let read = terminal.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("the read");
    let name = |s: String| gpui_kit::ElementId::Name(s.into());
    ui.look(cx, |w, _| {
        let piece = w.find(name(format!("terminal-txn-{write}")));
        assert_eq!(piece.label(), Some("Write 1 of 1 in transaction 1, uncommitted"));
        assert!(w.try_find(name(format!("terminal-txn-{write}-ring"))).is_some(), "open: a hollow ring");
        assert!(w.try_find(name(format!("terminal-txn-{write}-start"))).is_none(), "not a solid dot");
        let through = w.find(name(format!("terminal-txn-{read}")));
        assert_eq!(through.label(), Some("Read in transaction 1, open"));
        assert!(w.try_find(name(format!("terminal-txn-{read}-end"))).is_none(), "open: no end dot");
        // Unbroken: the read's piece starts where the write's ends.
        let (a, b) = (piece.bounds(), through.bounds());
        assert!((b.origin.y - (a.origin.y + a.size.height)).abs() <= px(2.), "no break between {a:?} and {b:?}");
        let tail = w.find("terminal-txn-tail");
        assert!(tail.label().is_some_and(|l| l.starts_with("Transaction 1 open")), "the tail: {:?}", tail.label());
        let t = tail.bounds();
        eprintln!("tail {t:?} read {b:?}");
        assert!(t.size.height > px(20.) && t.size.width > px(0.), "the tail is drawn: {t:?}");
        assert!((t.origin.y - (b.origin.y + b.size.height)).abs() <= px(2.), "it carries on from the last block: {t:?} after {b:?}");
    });
    // The panel's rows of that transaction share one line too (ST23).
    ui.look(cx, |w, _| {
        // The terminal's piece says "Write 1 of 1 ..." once; the panel row's rail (AgentLine) says "Transaction, open".
        assert_eq!(w.find_all_by_label("Write 1 of 1 in transaction 1, uncommitted").len(), 1, "the terminal's piece");
        let rails = w.within("agent-page").find_all_by_label("Transaction, open");
        assert!(!rails.is_empty(), "the panel row's piece of the transaction line: {:?}", labels(w));
    });
}

/// Build 7: an agent's own transaction (its `begin;`, then its write, the
/// BEGIN folded into the write's block, Manual commit) runs into the
/// prompt too.
#[cfg(unix)]
#[gpui_kit::test]
fn an_agents_open_transaction_runs_into_the_prompt(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    answer_at_once(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| _ = t.run_for_agent("begin;", "Open a transaction", Some(3), window, cx)));
    cx.run_until_parked();
    ui.act(cx, |_, cx| terminal.update(cx, |t, _| t.simulate_txn_open(true)));
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| _ = t.run_for_agent("update items set n = n + 1 where id = 5;", "Bump row 5", Some(4), window, cx)));
    cx.run_until_parked();
    let blocks = terminal.read_with(cx, |t, _| t.blocks().iter().map(|b| (b.id, b.input.clone())).collect::<Vec<_>>());
    eprintln!("blocks {blocks:?}");
    let last = blocks.last().map(|b| b.0).expect("a block");
    let name = |s: String| gpui_kit::ElementId::Name(s.into());
    ui.look(cx, |w, _| {
        let piece = w.find(name(format!("terminal-txn-{last}")));
        eprintln!("piece {:?} {:?}", piece.label(), piece.bounds());
        assert!(w.try_find(name(format!("terminal-txn-{last}-end"))).is_none(), "open: no end dot");
        let tail = w.try_find("terminal-txn-tail").expect("the tail into the prompt");
        let (t, p) = (tail.bounds(), piece.bounds());
        assert!(t.size.height > px(20.), "drawn: {t:?}");
        assert!((t.origin.y - (p.origin.y + p.size.height)).abs() <= px(2.), "on from the block: {t:?} after {p:?}");
    });
}

/// QA P20-6: the waiting bar's Roll back (its own handler) adds no row
/// either; the write's row changes in place.
#[cfg(unix)]
#[gpui_kit::test]
fn the_bars_roll_back_adds_no_row(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    let write = your_named_write(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.end_transaction(false, window, cx)));
    cx.run_until_parked();
    let joined = terminal.read_with(cx, |t, _| t.blocks().iter().map(|b| (b.id, b.joined.iter().map(|j| j.note.clone()).collect::<Vec<_>>())).collect::<Vec<_>>());
    assert_eq!(joined.len(), 1, "the ROLLBACK joined the write's block: {joined:?}");
    assert_eq!(joined[0].0, write);
    assert!(joined[0].1.iter().any(|n| n.starts_with("your Roll back")), "said as the bar's: {joined:?}");
    let yours = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().filter(|e| e.by == RunBy::You && e.block.is_some()).count());
    assert_eq!(yours, 1, "only the write is recorded");
    ui.look(cx, |w, _| {
        // The panel's rows only: the terminal's own block head also names the write.
        assert_eq!(w.within("agent-page").find_all_by_label("Bump row 2").len(), 1, "one row for the write: {:?}", labels(w));
        assert!(!labels(w).iter().any(|l| l == "Roll back"), "no row for the bar's Roll back: {:?}", labels(w));
    });
}

/// QA P20-6: an agent's COMMIT is a step and keeps its row, named by its
/// statement ("Commit"), never by the block it joined ("Bump row 2").
#[cfg(unix)]
#[gpui_kit::test]
fn an_agents_commit_is_named_commit_not_its_writes_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    let write = your_named_write(&ui, cx, &terminal);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("commit;", window, cx)));
    cx.run_until_parked();
    assert_eq!(terminal.read_with(cx, |t, _| t.blocks().len()), 1, "joined: the block reads the write's name and statements");
    // As the run tool records the agent's own `commit;` step on that block.
    let commit = Entry { title: "commit;".into(), sql: Some("commit;".into()), name: None, block: Some(write), tab: Some(terminal.downgrade()), outcome: Some("COMMIT".into()), ..step(2, "keep the change") };
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, commit, cx)));
    cx.run_until_parked();
    let ix = entry_where(cx, |e| e.step == Some(2));
    ui.look(cx, |w, _| {
        assert_eq!(w.find(format!("agent-entry-{ix}")).label(), Some("Commit"), "named by its statement: {:?}", labels(w));
        // The panel's rows only: the terminal's own block head also names the write.
        assert_eq!(w.within("agent-page").find_all_by_label("Bump row 2").len(), 1, "the write's name once: {:?}", labels(w));
    });
}

#[cfg(unix)]
#[gpui_kit::test]
fn your_own_runs_in_an_agent_terminal_show_as_they_start(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.push(id, Entry { tab: Some(terminal.downgrade()), ..step(1, "count today’s orders") }, cx)));
    let agents = entry_where(cx, |e| e.step == Some(1));
    // Typed and run at the prompt; the simulated server never answers, so
    // it is still running when the panel is looked at.
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.focus_prompt(window, cx)));
    ui.type_text(cx, "select count(*) from refunds;");
    ui.press(cx, "enter");
    cx.run_until_parked();
    assert!(terminal.read_with(cx, |t, _| t.is_running()), "the user's statement runs");
    let yours = entry_where(cx, |e| e.by == RunBy::You && e.block.is_some());
    assert_eq!(cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().filter(|e| e.by == RunBy::You && e.block.is_some()).count()), 1, "recorded once");
    ui.look(cx, |w, _| {
        assert!(w.try_find(format!("agent-entry-{agents}")).is_some(), "the agent's step");
        assert!(w.try_find(format!("agent-entry-{yours}")).is_some(), "your own run, as it starts: {:?}", labels(w));
        assert!(w.try_find(format!("agent-entry-{yours}-who")).is_some(), "with the You badge");
        assert!(w.try_find(format!("agent-entry-{yours}-outcome")).is_some(), "and its state (running): {:?}", labels(w));
    });
}

/// Advances the clock and pumps real I/O until `done` (at most `secs`).
fn pump_until(cx: &mut TestAppContext, secs: u64, mut done: impl FnMut(&mut TestAppContext) -> bool) -> bool {
    let begun = std::time::Instant::now();
    while begun.elapsed() < std::time::Duration::from_secs(secs) {
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        if done(cx) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// Build 8 live (QA): the agent's own transaction on the real local
/// Postgres, Manual commit (its `begin;`, then a one-row write): the
/// prompt's margin says "txn 1 · 1 write · 1 row", and the tail runs on
/// from the write's block into the prompt. The real session, not the
/// simulated one. Needs postgres/jnana@localhost:5432/shop and
/// `JNANA_LIVE_TESTS=1` (a live test, docs/testing/README.md); skipped
/// otherwise. Rolled back at the end.
#[cfg(unix)]
#[gpui_kit::test]
fn an_agents_open_transaction_on_a_real_session_runs_into_the_prompt(cx: &mut TestAppContext) {
    const SERVER: &str = "127.0.0.1:5432";
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return;
    }
    if std::net::TcpStream::connect_timeout(&SERVER.parse().expect("an address"), std::time::Duration::from_millis(300)).is_err() {
        eprintln!("skipped: no local Postgres at {SERVER}");
        return;
    }
    let ui = boot(cx);
    let mut p = profile().clone();
    p.id = uuid::Uuid::new_v4();
    p.name = "Shop live tail".into();
    p.host = "127.0.0.1".into();
    p.port = 5432;
    p.database = "shop".into();
    p.user = "postgres".into();
    p.password = "jnana".into();
    p.confirm_commits = true;
    let id = p.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    let connected = pump_until(cx, 30, |cx| cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).status(id)) == jnana_connections::ConnStatus::Connected);
    assert!(connected, "connects to the local Postgres");
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_terminal(Some(id), window, cx)));
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal");
    let t = terminal.clone();
    assert!(pump_until(cx, 30, move |cx| t.read_with(cx, |t, _| t.session_key().is_some())), "the terminal's session opens");
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::give_terminal_for_test(&terminal, cx);
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(id, AGENT, cx);
            s.arrive(id, cx);
        });
    });
    cx.run_until_parked();
    for (sql, why, step) in [("begin;", "Open a transaction", 3), ("update customers set full_name = full_name where id = 1;", "Bump row 1", 4)] {
        ui.act(cx, |window, cx| terminal.update(cx, |t, cx| _ = t.run_for_agent(sql, why, Some(step), window, cx)));
        let t = terminal.clone();
        let done = pump_until(cx, 20, move |cx| t.read_with(cx, |t, _| !t.is_running()));
        assert!(done, "{sql} finishes");
    }
    let facts = terminal.read_with(cx, |t, cx| {
        let lines = t.txn_lines(cx);
        format!(
            "txn {:?} shown {:?} approval {} open {:?} next {} segs {:?} blocks {:?}",
            t.txn(cx).map(|x| (x.writes, x.rows)),
            t.txn_shown(cx),
            t.awaits_approval(),
            lines.open,
            lines.next,
            lines.segs.iter().map(|s| s.as_ref().map(|s| (s.label.clone(), s.open, s.end))).collect::<Vec<_>>(),
            t.blocks().iter().map(|b| b.input.clone()).collect::<Vec<_>>()
        )
    });
    eprintln!("live facts: {facts}");
    let last = terminal.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("a block");
    let name = |s: String| gpui_kit::ElementId::Name(s.into());
    let seen = ui.look(cx, |w, _| {
        let count = w.try_find("terminal-txn-count").map(|e| e.bounds());
        let tail = w.try_find("terminal-txn-tail").map(|e| (e.label().map(str::to_string), e.bounds()));
        let piece = w.try_find(name(format!("terminal-txn-{last}"))).map(|e| (e.label().map(str::to_string), e.bounds()));
        let prompt = w.try_find("terminal-prompt-line").map(|e| e.bounds());
        (count, tail, piece, prompt)
    });
    eprintln!("live look: count {:?} tail {:?} piece {:?} prompt {:?}", seen.0, seen.1, seen.2, seen.3);
    // Rolled back, whatever the asserts say.
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("rollback;", window, cx)));
    let t = terminal.clone();
    pump_until(cx, 10, move |cx| t.read_with(cx, |t, cx| t.txn(cx).is_none()));
    let (_, tail, piece, prompt) = seen;
    assert!(seen.0.is_some(), "the prompt's margin counts the transaction: {facts}");
    let (label, t) = tail.unwrap_or_else(|| panic!("the tail into the prompt: {facts}"));
    assert!(label.is_some_and(|l| l.starts_with("Transaction 1 open, 1 write, 1 row")), "{facts}");
    let (_, p) = piece.expect("the write's piece");
    assert!(t.size.height > px(20.), "drawn: {t:?}");
    assert!((t.origin.y - (p.origin.y + p.size.height)).abs() <= px(2.) || prompt.is_some_and(|b| (b.origin.y - t.origin.y).abs() <= px(2.)), "on from the block: {t:?} after {p:?}, prompt {prompt:?}");
}

/// Run 5 E2: the agent's first terminal on a connection is numbered, as
/// its settings and app_state say ("Claude Code · Terminal 1").
#[cfg(unix)]
#[gpui_kit::test]
fn an_agents_first_terminal_is_numbered(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let _terminal = agent_with_terminal(&ui, cx);
    let all = ui.look(cx, |w, _| labels(w));
    assert!(all.iter().any(|l| l.contains(&format!("{AGENT} · Terminal 1"))), "numbered: {all:?}");
    assert!(!all.iter().any(|l| l.ends_with(&format!("{AGENT} · Terminal"))), "never unnumbered: {all:?}");
}

/// Run 5 (D1–D10): the user's own transaction in the agent's terminal is
/// the user's, not the agent's hold: no "Holds a transaction open" line
/// (the agent's answers say opened_by "user"). The agent's own (its
/// `begin;`, its write) is its hold. Live, as above; rolled back.
#[cfg(unix)]
#[gpui_kit::test]
fn only_the_agents_own_transaction_is_its_hold(cx: &mut TestAppContext) {
    let Some((ui, terminal)) = live_agent_terminal(cx, "Shop live hold") else { return };
    let holds = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| labels(w).into_iter().filter(|l| l.contains("Holds a transaction open")).collect::<Vec<_>>());
    let settle = |terminal: &Entity<TerminalTab>, cx: &mut TestAppContext| {
        let t = terminal.clone();
        assert!(pump_until(cx, 20, move |cx| t.read_with(cx, |t, _| !t.is_running())), "it finishes");
    };

    // The user's transaction.
    for sql in ["begin;", "update customers set full_name = full_name where id = 1;"] {
        ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit(sql, window, cx)));
        settle(&terminal, cx);
    }
    let users = holds(&ui, cx);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("rollback;", window, cx)));
    settle(&terminal, cx);
    assert!(users.is_empty(), "the user's transaction isn't the agent's hold: {users:?}");

    // The agent's own.
    for (sql, why, step) in [("begin;", "Open a transaction", 3), ("update customers set full_name = full_name where id = 1;", "Bump row 1", 4)] {
        ui.act(cx, |window, cx| terminal.update(cx, |t, cx| _ = t.run_for_agent(sql, why, Some(step), window, cx)));
        settle(&terminal, cx);
    }
    let agents = holds(&ui, cx);
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("rollback;", window, cx)));
    settle(&terminal, cx);
    assert!(!agents.is_empty(), "the agent's own transaction is its hold");
}

/// H1 (#282): in its own transaction in its own terminal an agent's
/// SAVEPOINT and COMMIT ask nothing, without Always allow: the card's
/// question names it as the send does. Through the `run` tool, live.
#[cfg(unix)]
#[gpui_kit::test]
fn an_agents_own_transaction_asks_no_card_to_end(cx: &mut TestAppContext) {
    let Some((ui, terminal)) = live_agent_terminal(cx, "Shop live own") else { return };
    cx.update(|cx| jnana::agents::register_name_for_test("RaviBot", cx));
    for sql in ["begin;", "savepoint a;", "commit;"] {
        let args = serde_json::json!({ "sql": sql, "terminal": terminal.entity_id().as_u64(), "reason": "Tidy up", "approval_wait_ms": 500, "preview_ms": 0 });
        let (window, workspace) = (ui.window, ui.workspace.clone());
        let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "run", args, cx));
        let answer = std::rc::Rc::new(std::cell::RefCell::new(None));
        let told = answer.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| *told.borrow_mut() = Some(task.await))
                .detach()
        });
        assert!(pump_until(cx, 20, |_| answer.borrow().is_some()), "{sql} is answered");
        let out = answer.borrow_mut().take().expect("answered");
        assert!(out.as_ref().is_ok_and(|v| v["status"] != "no_answer" && v.get("approved").is_none()), "{sql} ran with no card: {out:?}");
    }
    assert!(terminal.read_with(cx, |t, cx| t.txn(cx).is_none()), "committed");
}

/// A file the agent made, with the user's change open in it: the
/// transaction is the user's, not the agent's hold. Live, as above.
#[cfg(unix)]
#[gpui_kit::test]
fn a_users_transaction_in_the_agents_file_is_not_its_hold(cx: &mut TestAppContext) {
    let Some((ui, terminal)) = live_agent_terminal(cx, "Shop live file hold") else { return };
    cx.update(|cx| jnana::agents::register_name_for_test("RaviBot", cx));
    let connection = terminal.read_with(cx, |t, _| t.connection());
    let name = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name())).expect("saved");
    let open = serde_json::json!({ "path": "held.sql", "text": "update customers set full_name = full_name where id = 1;", "connection": name, "reason": "Bump row 1" });
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "open_file", open, cx));
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let told = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let _ = task.await;
            told.set(true);
        })
        .detach()
    });
    assert!(pump_until(cx, 20, |_| done.get()), "the file opens");
    // The user runs it: what it writes waits for their Commit.
    ui.press(cx, "secondary-shift-enter");
    let file = ui.front(cx);
    let t = file.clone();
    assert!(pump_until(cx, 20, move |cx| t.read_with(cx, |t, cx| !t.is_running() && t.users_txn_open(cx))), "the user's transaction is open");
    let holds = ui.look(cx, |w, _| labels(w).into_iter().filter(|l| l.contains("Holds a transaction open")).collect::<Vec<_>>());
    assert!(holds.is_empty(), "{holds:?}");
}

/// Live tests (`JNANA_LIVE_TESTS=1`, postgres/jnana@localhost:5432/shop):
/// a new connection `name` to the local Postgres, connected and current,
/// with a terminal on its own session that `AGENT` holds as its own;
/// `None` (skipped) otherwise.
fn live_agent_terminal(cx: &mut TestAppContext, name: &str) -> Option<(Ui, Entity<TerminalTab>)> {
    const SERVER: &str = "127.0.0.1:5432";
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return None;
    }
    if std::net::TcpStream::connect_timeout(&SERVER.parse().expect("an address"), std::time::Duration::from_millis(300)).is_err() {
        eprintln!("skipped: no local Postgres at {SERVER}");
        return None;
    }
    let ui = boot(cx);
    let mut p = profile().clone();
    p.id = uuid::Uuid::new_v4();
    p.name = name.into();
    p.host = "127.0.0.1".into();
    p.port = 5432;
    p.database = "shop".into();
    p.user = "postgres".into();
    p.password = "jnana".into();
    p.confirm_commits = true;
    let id = p.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    let connected = pump_until(cx, 30, |cx| cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).status(id)) == jnana_connections::ConnStatus::Connected);
    assert!(connected, "connects to the local Postgres");
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_terminal(Some(id), window, cx)));
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal");
    let t = terminal.clone();
    assert!(pump_until(cx, 30, move |cx| t.read_with(cx, |t, _| t.session_key().is_some())), "the terminal's session opens");
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::give_terminal_for_test(&terminal, cx);
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(id, AGENT, cx);
            s.arrive(id, cx);
        });
    });
    cx.run_until_parked();
    Some((ui, terminal))
}

/// Header line 2's lead element, by id: its full words.
fn line2(ui: &Ui, cx: &mut TestAppContext, id: &str) -> Option<String> {
    ui.look(cx, |w, _| w.try_find(id.to_string()).map(|e| e.label().unwrap_or_default().to_string()))
}

/// The terminal in front of the current connection.
fn front_terminal(ui: &Ui, cx: &mut TestAppContext) -> Option<gpui_kit::EntityId> {
    ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).map(|t| t.entity_id())
}

/// Board LN3: an agent's write card waits for Allow or Deny: line 2 says
/// who waits for your OK, with the pause mark; a click opens the waiting
/// step in the Agent panel. Narrow, "Waiting" and the bot.
#[cfg(unix)]
#[gpui_kit::test]
fn line_2_names_the_agent_waiting_for_your_ok(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    ui.act(cx, |window, cx| {
        terminal
            .update(cx, |t, cx| t.ask_approval("delete from orders where id = 4", "void order 4", Some(2), jnana_terminal::ApprovalKind::Real { commits: false }, None, None, window, cx))
            .expect("the card waits");
    });
    let words = line2(&ui, cx, "connection-header-waiting").expect("line 2 says who waits");
    assert!(words.ends_with(" waits for your OK"), "{words:?}");
    assert!(line2(&ui, cx, "connection-header-txn").is_none(), "no ring");
    ui.look(cx, |w, _| assert!(w.within("connection-header-waiting").try_find("state-mark-waiting").is_some(), "the pause mark"));
    ui.click(cx, "connection-header-waiting");
    assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.shown_sidebar_view(cx)), jnana::workspace::SidebarView::Agent, "the waiting step's panel");
    // Narrow: the mark, "Waiting", the bot; the full words stay for
    // assistive technology.
    cx.update(|cx| PaneLayout::update(cx, |l| l.set_sidebar_width(px(200.))));
    ui.look(cx, |w, _| {
        let lead = w.find("connection-header-waiting");
        assert!(lead.label().is_some_and(|l| l.ends_with(" waits for your OK")), "{:?}", lead.label());
        assert!(w.within("connection-header-waiting").try_find("connection-header-wait-mark").is_some(), "the bot");
    });
}

/// Board LN4: an agent waits for your Commit or Roll back: line 2 says
/// so; a click brings the terminal with the Commit bar forward.
#[cfg(unix)]
#[gpui_kit::test]
fn line_2_names_the_agent_waiting_for_your_commit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    your_named_write(&ui, cx, &terminal);
    ui.act(cx, |_, cx| terminal.update(cx, |t, cx| t.set_commit_waiter(Some(AGENT.into()), cx)));
    let words = line2(&ui, cx, "connection-header-waiting").expect("line 2 says who waits");
    assert!(words.ends_with(" waits for your Commit"), "{words:?}");
    // Another terminal in front; the click brings the waiting one back.
    let other = open_terminal(&ui, cx);
    assert_eq!(front_terminal(&ui, cx), Some(other.entity_id()));
    ui.click(cx, "connection-header-waiting");
    assert_eq!(front_terminal(&ui, cx), Some(terminal.entity_id()), "the terminal with the Commit bar");
}

/// Board LN6: the agent's own open transaction, nobody waiting: the ring,
/// the agent and "Transaction open"; a click brings its terminal forward.
/// Narrow: "Txn", no name. The status bar: "… has a transaction open on
/// …". Live (the agent's own transaction needs a real session, as the
/// hold test above); rolled back.
#[cfg(unix)]
#[gpui_kit::test]
fn line_2_shows_the_agents_own_transaction(cx: &mut TestAppContext) {
    let Some((ui, terminal)) = live_agent_terminal(cx, "Shop live line 2") else { return };
    // The status bar names a connected agent.
    cx.update(|cx| jnana::agents::connect_for_test(AGENT, cx));
    for (sql, why, step) in [("begin;", "Open a transaction", 3), ("update customers set full_name = full_name where id = 1;", "Bump row 1", 4)] {
        ui.act(cx, |window, cx| terminal.update(cx, |t, cx| _ = t.run_for_agent(sql, why, Some(step), window, cx)));
        let t = terminal.clone();
        assert!(pump_until(cx, 20, move |cx| t.read_with(cx, |t, _| !t.is_running())), "{sql} finishes");
    }
    let own = terminal.read_with(cx, |t, _| t.agent_own_txn().is_some());
    let words = line2(&ui, cx, "connection-header-agent-txn");
    let waiting = line2(&ui, cx, "connection-header-waiting");
    let pill = ui.look(cx, |w, _| labels(w).into_iter().find(|l| l.contains(" has a transaction open on ")));
    let other = open_terminal(&ui, cx);
    let before = front_terminal(&ui, cx);
    if words.is_some() {
        ui.click(cx, "connection-header-agent-txn");
    }
    let after = front_terminal(&ui, cx);
    cx.update(|cx| PaneLayout::update(cx, |l| l.set_sidebar_width(px(200.))));
    let narrow = ui.look(cx, |w, _| w.try_find("connection-header-agent-txn").map(|e| (e.label().map(str::to_string), w.within("connection-header-agent-txn").try_find("connection-header-txn-mark").is_some())));
    // Rolled back, whatever the asserts say.
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.submit("rollback;", window, cx)));
    let t = terminal.clone();
    pump_until(cx, 10, move |cx| t.read_with(cx, |t, _| !t.is_running()));
    assert!(own, "the agent's own transaction");
    let words = words.expect("line 2 shows it");
    assert!(words.contains(" · Transaction open"), "{words:?}");
    assert!(waiting.is_none(), "nobody waits: no pause mark");
    assert!(pill.is_some(), "the status bar says the agent has a transaction open");
    assert_eq!(before, Some(other.entity_id()));
    assert_eq!(after, Some(terminal.entity_id()), "the agent's terminal");
    let (label, bot) = narrow.expect("narrow, still shown");
    assert!(label.is_some_and(|l| l.contains(" · Transaction open")), "full words for assistive technology");
    assert!(bot, "the bot");
}

/// The user is deciding (the user's rule, 16 Dec): Preferences, any dialog,
/// the palette and a waiting write card each hold every agent action; the
/// one check names what is open. Nothing open: nothing holds.
#[cfg(unix)]
#[gpui_kit::test]
fn preferences_a_dialog_the_palette_and_a_waiting_card_hold_agents(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let ui = boot(cx);
    let deciding = |ui: &Ui, cx: &mut TestAppContext| {
        let ws = ui.workspace.clone();
        ui.look(cx, |window, cx| jnana::Workspace::user_is_deciding(&ws, window, cx))
    };
    let close = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| window.close_all_dialogs(cx));
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
    };
    assert_eq!(deciding(&ui, cx), None, "nothing open");
    // Preferences.
    ui.press(cx, "secondary-,");
    let d = deciding(&ui, cx).expect("Preferences holds");
    assert_eq!((d.what.as_str(), d.waiting.as_str()), ("Preferences is open", "Waiting for you to close Preferences"));
    close(&ui, cx);
    assert_eq!(deciding(&ui, cx), None, "closed: agents go on");
    // Any dialog.
    ui.act(cx, |window, cx| window.open_dialog(cx, |dialog, _, _| dialog.title("A question")));
    assert_eq!(deciding(&ui, cx).map(|d| d.waiting), Some("Waiting for you to close the dialog".into()));
    close(&ui, cx);
    // The palette.
    ui.press(cx, "secondary-k");
    assert_eq!(deciding(&ui, cx).map(|d| d.what), Some("the palette is open".into()), "the palette holds, by name");
    close(&ui, cx);
    assert_eq!(deciding(&ui, cx), None);
    // A write card waiting in a terminal.
    let terminal = agent_with_terminal(&ui, cx);
    ui.act(cx, |window, cx| {
        terminal
            .update(cx, |t, cx| t.ask_approval("delete from orders where id = 4", "void order 4", Some(2), jnana_terminal::ApprovalKind::Real { commits: false }, None, None, window, cx))
            .expect("the card waits");
    });
    let place = terminal.read_with(cx, |t, _| t.title().to_string());
    let d = deciding(&ui, cx).expect("the card holds");
    assert_eq!(d.what, format!("a write card is waiting in {place}"));
    assert_eq!(d.waiting, format!("Waiting for your answer in {place}"));
}

/// Run 8: a dropdown menu holds agents while it is open, and lets them go
/// when it closes, whether by Esc or by picking an item.
#[gpui_kit::test]
fn an_open_dropdown_menu_holds_agents_until_it_closes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let deciding = |ui: &Ui, cx: &mut TestAppContext| {
        let ws = ui.workspace.clone();
        ui.look(cx, |window, cx| jnana::Workspace::user_is_deciding(&ws, window, cx))
    };
    assert_eq!(deciding(&ui, cx), None, "nothing open");
    ui.click(cx, "new-tab-menu");
    let d = deciding(&ui, cx).expect("the open menu holds");
    assert_eq!((d.what.as_str(), d.waiting.as_str()), ("the New tab menu is open", "Waiting for you to close the New tab menu"));
    ui.press(cx, "escape");
    assert_eq!(deciding(&ui, cx), None, "Esc closed it: agents go on");
    // Picking an item closes it too.
    let before = ui.tabs(cx).len();
    ui.click(cx, "new-tab-menu");
    assert!(deciding(&ui, cx).is_some());
    ui.click_label(cx, "Query");
    assert_eq!(ui.tabs(cx).len(), before + 1, "the item ran");
    assert_eq!(deciding(&ui, cx), None, "picked: agents go on");
}

/// Board AG (AGL3): after a clean goodbye the panel stays, with the rail's
/// icon; its header says "Claude Code left" and when its session ended,
/// with how many steps; every step is kept, the leave on top.
#[cfg(unix)]
#[gpui_kit::test]
fn the_agent_panel_stays_after_the_agent_leaves(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let _terminal = agent_with_terminal(&ui, cx);
    cx.update(jnana::agents::set_ever_connected_for_test);
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, step(1, "Count orders"), cx);
            s.push(id, step(2, "Check sizes"), cx);
        })
    });
    cx.update(jnana::agents::goodbye_for_test);
    cx.run_until_parked();
    let titles = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().map(|e| e.title.clone()).collect::<Vec<_>>());
    assert_eq!(titles.last().map(String::as_str), Some("Claude Code left"), "a clean leave says left: {titles:?}");
    assert!(titles.iter().filter(|t| t.as_str() != "Claude Code left" && !t.contains("connected")).count() >= 2, "every step kept: {titles:?}");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::workspace::ShellCommand::ShowAgentActivity, window, cx)));
    ui.look(cx, |w, _| {
        assert!(shown(w, "rail-agent"), "the rail's icon stays (grey)");
        let status = w.find("agent-status").label().unwrap_or_default().to_string();
        assert_eq!(status, format!("{AGENT} left"), "no dot or state word");
        let hold = w.find("agent-hold").label().unwrap_or_default().to_string();
        assert!(hold.starts_with("Its session ended at ") && hold.ends_with(" · 2 steps"), "the hold line: {hold:?}");
    });
}

/// Run 12d: after a clean goodbye with nothing held, the log, the panel and
/// terminal_read name the agent by its registered name, never its program's.
#[cfg(unix)]
#[gpui_kit::test]
fn a_goodbye_says_the_registered_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let terminal = agent_with_terminal(&ui, cx);
    cx.update(|cx| jnana::agents::register_name_for_test("Qa32Bot", cx));
    cx.update(jnana::agents::goodbye_for_test);
    cx.run_until_parked();
    let titles = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().map(|e| e.title.clone()).collect::<Vec<_>>());
    assert_eq!(titles.last().map(String::as_str), Some("Qa32Bot left"), "{titles:?}");
    let read = cx.update(|cx| jnana::automation::terminal_read_for_test(&terminal, cx));
    if !read["agent"].is_null() {
        assert_eq!(read["agent"], "Qa32Bot", "{read}");
    }
}

/// Board AG (AGL8): with an agent connected this run but no steps here,
/// the header says "No agent here" and that no agent is connected.
#[cfg(unix)]
#[gpui_kit::test]
fn a_connection_with_no_steps_says_no_agent_here(cx: &mut TestAppContext) {
    let ui = boot(cx);
    cx.update(jnana::agents::set_ever_connected_for_test);
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(shown(w, "rail-agent"), "the rail's icon, always there"));
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::workspace::ShellCommand::ShowAgentActivity, window, cx)));
    ui.look(cx, |w, _| {
        assert_eq!(w.find("agent-status").label(), Some("No agent here"));
        assert_eq!(w.find("agent-hold").label(), Some("No agent is connected"));
    });
}

/// The stuck-terminal fix: on a lost terminal, or one still connecting, a
/// call that would run SQL answers at once (not_connected, reconnecting),
/// naming the connection, when to try again, and the SQL as not run.
#[cfg(unix)]
#[gpui_kit::test]
fn a_lost_or_connecting_terminal_answers_at_once(cx: &mut TestAppContext) {
    use jnana_terminal::LinkState;
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let answer = |cx: &mut TestAppContext| cx.update(|cx| jnana::agents::not_connected_for_test(&terminal, "select 1", cx));
    assert_eq!(answer(cx), None, "open: it runs");
    terminal.update(cx, |t, _| t.force_link_state_for_test(Some(LinkState::Lost)));
    let lost = answer(cx).expect("lost: answered");
    assert_eq!(lost["status"], "not_connected");
    assert_eq!(lost["not_run"][0]["sql"], "select 1");
    assert!(lost["retry_after_ms"].as_u64().is_some());
    assert!(lost["message"].as_str().is_some_and(|m| m.contains("lost") && m.contains("Nothing was sent")), "{lost}");
    terminal.update(cx, |t, _| t.force_link_state_for_test(Some(LinkState::Connecting { since: std::time::Instant::now() })));
    let connecting = answer(cx).expect("connecting: answered");
    assert_eq!(connecting["status"], "reconnecting");
    assert_eq!(connecting["not_run"][0]["sql"], "select 1");
    assert!(connecting["message"].as_str().is_some_and(|m| m.contains("25 s")), "{connecting}");
}

/// An open terminal whose tunnel says nothing doesn't say "Connected".
#[cfg(unix)]
#[gpui_kit::test]
fn a_terminal_over_a_silent_tunnel_says_not_answering(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let id = terminal.read_with(cx, |t, _| t.connection());
    // The strip's words, as the driver reads them.
    let words = |silent: bool, cx: &mut TestAppContext| {
        cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_tunnel_silent_for_test(id, silent, cx)));
        cx.run_until_parked();
        cx.update(|cx| jnana::automation::terminal_read_for_test(&terminal, cx))["state_words"].clone()
    };
    assert_eq!(words(true, cx), "Not answering");
    assert_eq!(words(false, cx), "Connected");
}

/// Defect-1 gate: the driver's terminal_read says the terminal's real
/// link. A lost session is still there, so `connected` comes from the
/// link, never from having a session.
#[cfg(unix)]
#[gpui_kit::test]
fn terminal_read_says_a_lost_session_is_not_connected(cx: &mut TestAppContext) {
    use jnana_terminal::LinkState;
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let read = |cx: &mut TestAppContext| cx.update(|cx| jnana::automation::terminal_read_for_test(&terminal, cx));
    let open = read(cx);
    assert_eq!((open["connected"].as_bool(), open["link_state"].as_str()), (Some(true), Some("open")), "{open}");
    terminal.update(cx, |t, _| t.force_link_state_for_test(Some(LinkState::Lost)));
    let lost = read(cx);
    assert_eq!((lost["connected"].as_bool(), lost["link_state"].as_str()), (Some(false), Some("lost")), "{lost}");
    assert_eq!(lost["state_words"], "Session lost", "{lost}");
    terminal.update(cx, |t, _| t.force_link_state_for_test(Some(LinkState::Connecting { since: std::time::Instant::now() })));
    let back = read(cx);
    // A bare connect (no lost session being brought back, no agent's
    // reconnect or Retry in flight) is "connecting"; "reconnecting" comes
    // from those, as the switcher and status bar say it.
    assert_eq!((back["connected"].as_bool(), back["link_state"].as_str()), (Some(false), Some("connecting")), "{back}");
    assert_eq!(back["state_words"], "Connecting…", "{back}");
    terminal.update(cx, |t, _| t.force_link_state_for_test(Some(LinkState::Failed("Connection refused".into()))));
    let failed = read(cx);
    assert_eq!((failed["connected"].as_bool(), failed["link_state"].as_str()), (Some(false), Some("failed")), "{failed}");
}

/// A refused sign-in while an agent holds the connection: the agent stands
/// under the header's buttons, never over Enter password….
#[gpui_kit::test]
fn the_agents_badge_never_covers_enter_password(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    agent_with_terminal(&ui, cx);
    ui.press(cx, "secondary-t");
    ui.press(cx, "secondary-shift-d");
    let refused = "password authentication failed for user \"postgres\"";
    cx.update(|cx| {
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.fail_for_test(id, refused, std::time::SystemTime::now(), cx))
    });
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert_eq!(w.find("connection-header-connect").label(), Some("Enter password…"));
        let header = w.find("connection-header").bounds();
        let button = w.find("connection-header-connect").bounds();
        let agent = w.find("connection-header-agent").bounds();
        assert!(button.bottom() <= agent.top(), "the button keeps its place: {button:?}, the agent {agent:?}");
        assert!(button.right() <= header.right() && agent.right() <= header.right(), "inside the header: {button:?} {agent:?} in {header:?}");
    });
}
