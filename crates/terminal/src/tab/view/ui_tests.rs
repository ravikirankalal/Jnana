//! Headless UI tests of the terminal tab's drawing (the view): the agent's
//! name on a block of a step opens that step's answer on the Agent page,
//! the margin, the cards and Run box, big-result frame budgets, and the
//! connection-state words. No test reaches a server except the two that
//! skip without the local test Postgres.
//!
//! Not here: the pure-helper unit tests of the view (`view.rs`'s own
//! `tests` module), and the tab's logic tests (`tab/tests.rs`).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, Bounds, ElementId, TestAppContext, Window, WindowBounds, WindowOptions, px, size};
use jnana_connections::ConnectionRegistry;
use uuid::Uuid;

use super::{TerminalEvent, TerminalTab};
use crate::block::{Block, BlockAgent, CodeRunStep, Mark, RunBy};
use crate::tab::collab::{Ask, AskOutcome};
use crate::tab::{AgentIdentity, ApprovalAnswer, ApprovalKind, CODE_RUN_ENDED, CODE_RUN_STOPPED};

/// QA Run 5 C8/C10: the agent's joined `commit;` is drawn in the same
/// keyword style whether its transaction began in the block (`begin;`
/// … `commit;`) or earlier (Autocommit off, then `update …;` and the
/// joined `commit;  -- sent by …`).
#[gpui_kit::test]
fn a_joined_end_is_a_keyword_with_or_without_its_begin(cx: &mut TestAppContext) {
    use gpui_kit::component::ActiveTheme as _;
    cx.update(|cx| gpui_kit::init(cx));
    let style_at = |styles: &super::SqlStyles, at: usize| styles.iter().find(|(r, _)| r.contains(&at)).map(|(_, s)| s.clone());
    let with_begin = "begin;\nupdate orders set status = 'paid' where id = 7;\ncommit;  -- sent by Qa21Bot · 18:40:02";
    let without = "update orders set status = 'paid' where id = 7;\ncommit;  -- sent by Qa21Bot · 18:43:13";
    cx.update(|cx| {
        let theme = cx.theme();
        let keyword = theme.highlight_theme.style("keyword").expect("the theme styles keywords");
        let c8 = super::statement_styles(with_begin, jnana_db::Engine::Postgres, theme);
        let c10 = super::statement_styles(without, jnana_db::Engine::Postgres, theme);
        let c8_commit = with_begin.rfind("commit").expect("commit");
        let c10_commit = without.find("commit").expect("commit");
        assert_eq!(style_at(&c8, 0), Some(keyword), "C8: begin; is a keyword");
        assert_eq!(style_at(&c8, c8_commit), Some(keyword), "C8: its commit; is a keyword");
        assert_eq!(style_at(&c10, c10_commit), Some(keyword), "C10: the joined commit; is a keyword too, not plain");
        assert_eq!(style_at(&c10, c10_commit), style_at(&c8, c8_commit), "the same either way");
    });
}

/// Live QA (12 Dec): "begin;" and its UPDATE are two rows; the Commit
/// bar sits under the UPDATE (the transaction's last row), not BEGIN.
#[test]
fn the_commit_bar_sits_under_the_transactions_last_row() {
    let blocks: Vec<Block> = [3, 4, 5].into_iter().map(|id| Block::new(id, "shop=#".into(), "SELECT 1;".into())).collect();
    assert_eq!(super::txn_last_block(Some(4), &blocks), Some(5), "BEGIN at 4, UPDATE at 5");
    assert_eq!(super::txn_last_block(Some(5), &blocks), Some(5));
    assert_eq!(super::txn_last_block(None, &blocks), Some(5), "no opening row known: the last");
    assert_eq!(super::txn_last_block(Some(4), &[]), None);
}

/// The Commit card says when the transaction rolls back by itself, and
/// Roll back no longer carries the time.
#[gpui_kit::test]
fn the_commit_card_says_when_the_transaction_rolls_back(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    cx.update(|cx| {
        tab.update(cx, |t, cx| {
            t.simulate_txn_open(true);
            t.simulate_rollback_in(Some(std::time::Duration::from_secs(252)));
            t.set_commit_waiter(Some("Qa21Bot".into()), cx);
        })
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("terminal-clock").label(), Some("Undone in 4:12 unless you commit"));
        assert_eq!(window.find("terminal-rollback").label(), Some("Roll back"));
        assert!(window.try_find("terminal-commit").is_some());
        assert!(window.try_find("terminal-txn-countdown").is_none(), "said once, on the card");
    })
    .expect("the window is open");
}

fn agent_block(id: u64, step: Option<u32>) -> Block {
    let mut b = Block::new(id, "shop=#".into(), "SELECT 1;".into());
    b.mark = Mark::Ok;
    b.finished = Some(chrono::Local::now());
    b.run_by = RunBy::Agent;
    b.agent = Some(BlockAgent {
        name: "Claude Code".into(),
        reason: "Check the server answers".into(),
        step,
        from_history: false,
        approved: None,
        added: Vec::new(),
        always_allowed: None,
        sent_by: None,
        code_run: None,
        display: None,
        autocommit: None,
    });
    b
}

#[gpui_kit::test]
fn the_margin_s_step_button_shows_its_step(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    steps_test(cx, window, tab);
}

/// C2 (the user's call): with Autocommit ticked, a write's block ends
/// with the faded "-- committed by Autocommit · its time" line (no
/// COMMIT was sent); a read's block has none; Copy keeps only the SQL.
#[gpui_kit::test]
fn an_autocommitted_write_shows_its_commit_comment(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let at = chrono::Local::now();
    let mk = |id: u64, sql: &str| {
        let mut b = Block::new(id, "shop=#".into(), sql.into());
        b.statements = vec![sql.into()];
        b.mark = Mark::Ok;
        b.finished = Some(at);
        b.at = Some(crate::block::BlockAt::default());
        b.autocommit = true;
        b
    };
    let update = "update orders set status = 'paid' where id = 7;";
    tab.update(cx, |t, cx| {
        t.blocks.push(mk(1, update));
        t.blocks.push(mk(2, "select count(*) from orders;"));
        t.next_block = 3;
        cx.notify();
    });
    cx.run_until_parked();
    let line = format!("-- committed by Autocommit · {}", at.format("%H:%M:%S"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(ElementId::from(("terminal-autocommit-note", 1usize))).is_some(), "the write ends with its line");
        assert!(window.try_find(ElementId::from(("terminal-autocommit-note", 2usize))).is_none(), "the read has none");
    })
    .expect("the test window is open");
    // The line's words, as the view draws them for that block.
    let drawn = tab.read_with(cx, |t, cx| {
        let (state, _) = t.block_txn(0, &t.blocks[0], cx);
        t.blocks[0].autocommit_note(state, t.blocks[0].writes(t.engine))
    });
    assert_eq!(drawn.as_deref(), Some(line.as_str()));
    let copied = tab.read_with(cx, |t, _| t.blocks[0].copy(crate::block::CopyPart::Statement));
    assert_eq!(copied, update, "never part of its SQL");
}

/// An agent's running statement your open transaction blocks (a row
/// lock): its margin says Waiting for you with its clock, the line
/// under it says why and how to cancel; back to running when it clears.
#[gpui_kit::test]
fn a_run_your_transaction_blocks_waits_for_you(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    tab.update(cx, |t, cx| {
        let mut b = agent_block(1, Some(3));
        b.mark = Mark::Running;
        b.finished = None;
        b.input = "update orders set status = 'paid' where id = 7;".into();
        b.statements = vec![b.input.clone()];
        t.blocks.push(b);
        t.next_block = 2;
        t.set_run_blocked(1, true, cx);
        assert!(t.run_blocked(1));
        // A block that isn't running is never marked.
        t.set_run_blocked(9, true, cx);
        assert!(t.run_blocked(1) && !t.run_blocked(9));
    });
    cx.run_until_parked();
    let state = ElementId::NamedInteger("terminal-block-state".into(), 1);
    let under = ElementId::from(("terminal-still-running", 1usize));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let label = window.find(state.clone()).label().map(str::to_string).unwrap_or_default();
        assert_eq!(label, "Waiting for you", "the waiting mark alone on its line");
        // Run 7: the clock on its own line under it, never clipped.
        let clock = window.find(ElementId::NamedInteger("terminal-block-wait-clock".into(), 1)).label().map(str::to_string).unwrap_or_default();
        assert!(clock.starts_with("Waiting ") && clock.ends_with(" s"), "the clock line: {clock}");
        let why = window.find(under.clone()).label().map(str::to_string).unwrap_or_default();
        assert!(why.starts_with("Waits for your open transaction: Commit or Roll back · ") && why.ends_with("or Esc cancels"), "{why}");
    })
    .expect("the test window is open");
    tab.update(cx, |t, cx| t.set_run_blocked(1, false, cx));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let label = window.find(state).label().map(str::to_string).unwrap_or_default();
        assert!(label.starts_with("Running · "), "the lock cleared: running again: {label}");
        assert!(window.try_find(under).is_none(), "under 1 s of running: no line");
    })
    .expect("the test window is open");
}

/// Run 6: a resumed agent shows its registered name, and a restored
/// terminal remembers it ("Qa21Bot · not connected"); the Commit bar's
/// Always allow names it too, never the program.
#[gpui_kit::test]
fn a_resumed_or_restored_agent_keeps_its_registered_name(cx: &mut TestAppContext) {
    let (_window, tab) = open_tab(cx);
    let saved = tab.update(cx, |t, cx| {
        t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
        assert_eq!(t.agent_display_name().as_deref(), Some("Claude Code"), "before it registers");
        t.set_agent_identity(Some(AgentIdentity { name: "Qa21Bot".into(), program: "Claude Code".into(), ..Default::default() }), cx);
        assert_eq!(t.agent_display_name().as_deref(), Some("Qa21Bot"));
        assert_eq!(t.shown_agent_name("Claude Code"), "Qa21Bot", "a transaction's writer is named by it");
        t.last_agent().expect("remembered")
    });
    assert_eq!((saved.name.as_str(), saved.display.as_deref()), ("Claude Code", Some("Qa21Bot")), "saved with the tab");
    // A restart: the restored terminal has no live agent, only its memory.
    let (_window2, restored) = open_tab(cx);
    restored.update(cx, |t, cx| {
        t.set_last_agent(Some(saved.clone()), cx);
        assert_eq!(t.last_agent().as_ref().map(|l| l.shown_name().to_string()).as_deref(), Some("Qa21Bot"), "Qa21Bot · not connected");
    });
}

/// The user's rule (16 Dec): a statement the agent asked the user to run
/// is the user's run. On a terminal whose agent has no grant (it asks
/// before writes), the user's Enter on its UPDATE gets no write card,
/// no agent Always allow or Autocommit, runs as the user, is still asked
/// the user's own safety questions, and its write opens the user's
/// transaction, never the agent's. The attribution stays: You + agent.
#[gpui_kit::test]
fn an_assisted_write_is_the_user_s_run_with_no_agent_permission(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let sql = "update orders set status = 'paid' where id = 7;";
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
            assert_eq!(t.allowances().agent, None, "no grant");
            t.ask_to_run(sql, "Mark paid", "the customer paid", Some(4), None, window, cx).expect("the ask goes in the prompt");
            let text = t.input(cx);
            t.take_ask_for_submit(&text);
            let mut b = crate::Block::new(1, "shop=#".into(), text.clone());
            b.statements = vec![sql.into()];
            t.stamp_block(&mut b);
            assert_eq!(b.run_by, RunBy::Assisted, "the user's run");
            let agent = b.agent.as_ref().expect("its attribution stays");
            assert_eq!((agent.approved.as_ref(), agent.always_allowed.as_ref(), agent.autocommit), (None, None, None), "no card, no agent Always allow, no agent Autocommit");
            assert_eq!(b.by().label("Claude Code"), "You + Claude");
            t.blocks.push(b);
            t.next_block = 2;
            assert!(t.approval_summary().is_none(), "no write card");
            assert!(!t.skips_question(1), "the user's own questions still ask");
            assert_eq!(super::super::writers(t.blocks.iter(), t.engine), (None, true), "its write is the user's transaction");
        });
    })
    .expect("the test window is open");
}

/// Whether the window drew element `id` this frame.
fn drawn(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, id: &'static str) -> bool {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(ElementId::from(id)).is_some()
    })
    .expect("the test window is open")
}

/// Boards AN5, WC (16 Dec): an agent's write in your own terminal (no
/// agent mode, no `set_agent`): the write card is the guest's, crisp
/// ("Qa21Bot wants to write in …", its reason as the one line), the
/// prompt line hidden while it waits; ↵ allows only with the keyboard on
/// the card, and then the card goes, keeps nothing, and the prompt is back. Deny leaves the struck block
/// "Denied · time"; a wait that ends leaves "Not run · no answer".
#[gpui_kit::test]
fn the_write_card_waits_alone_and_its_outcome_is_the_block_s_state(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let sql = "update orders set status = 'shipped' where id = 1042;";
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            window.focus(&t.focus, cx);
            t.ask_approval(sql, "The courier confirmed 1042 left", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("the card waits");
            assert!(t.card_waits());
            let a = t.collab.approval.as_ref().expect("its card");
            assert_eq!(a.reason, "The courier confirmed 1042 left");
            assert_eq!(t.card_agent_shown().as_deref(), Some("Qa21Bot"), "the guest's card");
        });
    })
    .expect("the test window is open");
    assert!(drawn(cx, window, "terminal-approval"), "the card");
    assert!(!drawn(cx, window, "terminal-prompt-line"), "the prompt line is hidden while the card waits");
    // ↵ and Esc with the keyboard elsewhere in the tab answer nothing.
    cx.update_window(window, |_, window, cx| {
        for key in ["enter", "secondary-enter", "escape"] {
            window.press(key, cx);
        }
    })
    .expect("the test window is open");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.card_waits() && t.approval_answer().is_none()), "a stray key answered the card");
    // ↵ with the keyboard on the card allows it.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| window.focus(t.card_focus.handle(), cx));
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        assert_eq!(t.approval_answer(), Some(ApprovalAnswer::Run));
        assert!(t.collab.approval.is_none() && t.collab.answers.is_empty(), "the card goes and keeps nothing");
        assert!(t.collab.pending_decided.as_deref().is_some_and(|d| d.starts_with("Allowed · ")), "the run's margin will say Allowed");
    });
    assert!(!drawn(cx, window, "terminal-approval"));
    assert!(drawn(cx, window, "terminal-prompt-line"), "the prompt is back");
    // Deny: the struck block says so.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("a second card");
            t.answer_approval(false, cx);
            let b = t.blocks.last().expect("the denied statement's block");
            assert!(b.denied && b.mark == Mark::Cancelled);
            assert!(b.decided.as_deref().is_some_and(|d| d.starts_with("Denied · ")), "{:?}", b.decided);
            assert_eq!(b.agent.as_ref().map(|a| a.name.as_str()), Some("Qa21Bot"));
            // The wait ends: "Not run · no answer".
            t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("a third card");
            t.withdraw_approval("10 minutes", cx);
            assert_eq!(t.blocks.last().and_then(|b| b.decided.clone()).as_deref(), Some(super::super::approval::NO_ANSWER));
            assert!(t.collab.approval.is_none() && t.collab.answers.is_empty());
        });
    })
    .expect("the test window is open");
    let state = ElementId::NamedInteger("terminal-block-state".into(), tab.read_with(cx, |t, _| t.blocks.last().map(|b| b.id).unwrap_or_default()));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(state).label(), Some(super::super::approval::NO_ANSWER), "the block's own state says it");
    })
    .expect("the test window is open");
}

/// A statement that commits by itself, with changes open: the card asks what
/// the person's prompt asks, not only that it can't be rolled back.
#[gpui_kit::test]
fn the_card_says_a_committing_statement_saves_the_open_changes(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.engine = jnana_db::Engine::Oracle;
            t.simulate_txn_open(true);
            window.focus(&t.focus, cx);
            t.ask_approval("create table t2 (id int);", "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("the card waits");
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("approval-commit-words").label(),
            Some("Allow runs it. CREATE TABLE commits by itself: it would commit the open transaction (1 write) first.")
        );
    })
    .expect("the test window is open");
}

/// A script whose first statement takes effect at once still has the card
/// say that a later one commits; one of MariaDB's exceptions asks as the list
/// does.
#[gpui_kit::test]
fn the_card_reads_past_a_statement_that_takes_effect_at_once(cx: &mut TestAppContext) {
    let foot = "Allow runs it. It commits by itself and can’t be rolled back.";
    let (window, tab) = open_tab(cx);
    for (sql, verb) in [("purge binary logs before now(); drop table x;", "DROP TABLE"), ("cache index t in default; drop table x;", "CACHE INDEX")] {
        for open in [false, true] {
            cx.update_window(window, |_, window, cx| {
                tab.update(cx, |t, cx| {
                    t.engine = jnana_db::Engine::MySql;
                    t.simulate_txn_open(open);
                    window.focus(&t.focus, cx);
                    t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("the card waits");
                });
                window.render_frame(cx);
                let found = window.find("approval-commit-words");
                let said = found.label();
                match open {
                    true => assert_eq!(said, Some(format!("Allow runs it. {verb} commits by itself: it would commit the open transaction (1 write) first.").as_str())),
                    false => assert_eq!(said, Some(foot)),
                }
                // The next card asks in its place.
                tab.update(cx, |t, cx| t.answer_approval(false, cx));
            })
            .expect("the test window is open");
            cx.run_until_parked();
        }
    }
}

/// A statement that takes effect at once, committing nothing, is never said
/// to wait for COMMIT.
#[gpui_kit::test]
fn the_card_says_what_takes_effect_at_once(cx: &mut TestAppContext) {
    use jnana_db::Engine::{MySql, Postgres};
    let (window, tab) = open_tab(cx);
    let at_once = |verb: &str| format!("Allow runs it. {verb} takes effect at once and can’t be rolled back.");
    let stays = |verb: &str| format!("Allow runs it. {verb} takes effect at once and can’t be rolled back; the open transaction stays open.");
    for (engine, sql, idle, open) in [
        (MySql, "purge binary logs before now();", at_once("PURGE BINARY LOGS"), stays("PURGE BINARY LOGS")),
        (MySql, "set global read_only = 1;", at_once("SET GLOBAL"), stays("SET GLOBAL")),
        (Postgres, "vacuum t;", at_once("VACUUM"), "VACUUM can’t run inside a transaction, and one is open: Commit or Roll back first.".to_string()),
        (MySql, "shutdown;", at_once("SHUTDOWN"), "Allow runs it. SHUTDOWN stops the server: the open transaction (1 write) is lost.".to_string()),
        (
            MySql,
            "set persist max_connections = 200;",
            "Allow runs it. SET PERSIST is saved at once and can’t be rolled back.".to_string(),
            "Allow runs it. SET PERSIST is saved at once and can’t be rolled back; the open transaction stays open.".to_string(),
        ),
        // The transaction is followed through the script.
        (
            Postgres,
            "commit; vacuum t;",
            at_once("VACUUM"),
            "Allow runs it. COMMIT saves the open transaction (1 write). VACUUM takes effect at once and can’t be rolled back.".to_string(),
        ),
        // Jnana's own BEGIN before a write is followed too.
        (
            Postgres,
            "update t set a = 1; vacuum t;",
            "VACUUM can’t run inside a transaction, and the statements before it open one. Put a COMMIT before it, or run it on its own.".to_string(),
            "VACUUM can’t run inside a transaction, and one is open: Commit or Roll back first.".to_string(),
        ),
        // The one open now is committed first: what is in the way is new.
        (
            Postgres,
            "commit; update t set a = 1; vacuum t;",
            "VACUUM can’t run inside a transaction, and the statements before it open one. Put a COMMIT before it, or run it on its own.".to_string(),
            "VACUUM can’t run inside a transaction, and the statements before it open one. Put a COMMIT before it, or run it on its own.".to_string(),
        ),
        (
            Postgres,
            "update t set a = 1; commit;",
            "Allow runs it. COMMIT saves the open transaction (1 write).".to_string(),
            "Allow runs it. COMMIT saves the open transaction (2 writes).".to_string(),
        ),
        (
            MySql,
            "begin; update t set a = 1;",
            "Allow runs it. It commits when Qa21Bot sends COMMIT.".to_string(),
            "Allow runs it. BEGIN commits by itself: it would commit the open transaction (1 write) first.".to_string(),
        ),
    ] {
        for (is_open, expected) in [(false, idle), (true, open)] {
            cx.update_window(window, |_, window, cx| {
                tab.update(cx, |t, cx| {
                    t.engine = engine;
                    t.simulate_txn_open(is_open);
                    window.focus(&t.focus, cx);
                    t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("the card waits");
                });
                window.render_frame(cx);
                assert_eq!(window.find("approval-commit-words").label(), Some(expected.as_str()), "{sql} {is_open}");
                // No Allow where Jnana would refuse the statement.
                if expected.contains("can’t run inside a transaction") {
                    tab.update(cx, |t, cx| t.answer_approval(true, cx));
                    assert_eq!(tab.read(cx).approval_answer(), None, "{sql}: Allow is off");
                }
                tab.update(cx, |t, cx| t.answer_approval(false, cx));
            })
            .expect("the test window is open");
            cx.run_until_parked();
        }
    }
}

/// What an agent's input is refused for before any card: the transaction
/// it would run in.
#[gpui_kit::test]
fn what_would_be_refused_inside_a_transaction_is_known_before_the_card(cx: &mut TestAppContext) {
    let (_window, tab) = open_tab(cx);
    tab.update(cx, |t, cx| {
        t.engine = jnana_db::Engine::Postgres;
        assert_eq!(t.refused_inside_txn("vacuum t;", cx), None, "none open");
        assert_eq!(t.refused_inside_txn("update t set a = 1; vacuum t;", cx), Some(("VACUUM".into(), false)));
        t.simulate_txn_open(true);
        assert_eq!(t.refused_inside_txn("vacuum t;", cx), Some(("VACUUM".into(), true)));
        assert_eq!(t.refused_inside_txn("commit; vacuum t;", cx), None);
    });
}

/// The card says allowing doesn't commit (no tick: every write waits for
/// COMMIT); Always allow writes has no key, only its menu item.
#[gpui_kit::test]
fn the_card_says_the_write_waits_and_always_allow_has_no_key(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            window.focus(&t.focus, cx);
            t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
            t.ask_approval("delete from t where id = 9;", "r", None, ApprovalKind::Real { commits: false }, None, None, window, cx).expect("the card waits");
        });
        window.render_frame(cx);
        assert_eq!(window.find("approval-commit-words").label(), Some("Allow runs it. It commits when Claude Code sends COMMIT."));
        // Not even with the keyboard on the card.
        tab.update(cx, |t, cx| window.focus(t.card_focus.handle(), cx));
        window.render_frame(cx);
        window.press("secondary-enter", cx);
        assert_eq!(tab.read(cx).approval_answer(), None, "⌘↵ answers nothing");
        // The menu's item (a click).
        window.dispatch_action(Box::new(crate::CardAlwaysAllow), cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        assert!(matches!(t.approval_answer(), Some(ApprovalAnswer::RunAlways(_))), "the menu: Always allow writes");
        assert!(t.collab.pending_decided.as_deref().is_some_and(|d| d.starts_with("Always allowed · ")));
    });
}

/// A door card's facts: one change of the user's, through `door`.
fn door_ask(door: jnana_db::Door, statement: &str) -> crate::DoorAsk {
    let sql = "delete from refunds where id = 3".to_string();
    crate::DoorAsk {
        door,
        parts: vec![jnana_db::Stake {
            by: jnana_db::Party::You,
            writes: vec![jnana_db::Counted { sql, by: Some(jnana_db::Party::You), released: false, rows: 1 }],
            uncounted: false,
            locked: false,
            setting: false,
        }],
        seen: None,
        statement: statement.into(),
        others: Vec::new(),
        widens: false,
    }
}

/// Board `shared-transaction`, T31 and T33: a commit asks with the standing
/// permission in its menu and ↵ allows on the card; a rollback offers none,
/// ↵ on the card denies, and Allow takes a click.
#[gpui_kit::test]
fn t31_t33_a_door_card_asks_and_a_rollback_s_keys_deny(cx: &mut TestAppContext) {
    use jnana_db::Door;

    let (window, tab) = open_tab(cx);
    for (door, statement, said, key_answers) in [
        (Door::Saves, "commit", "wants to commit 1 change", ApprovalAnswer::Run),
        (Door::Loses, "rollback", "wants to roll back 1 change", ApprovalAnswer::DontRun),
    ] {
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                window.focus(&t.focus, cx);
                t.ask_door(statement, "r", None, Some("Qa21Bot"), None, door_ask(door, statement), window, cx).expect("the card waits");
            });
            window.render_frame(cx);
            let title = window.find("door-card").label().map(str::to_string).unwrap_or_default();
            assert!(title.contains(said) && title.contains("all yours"), "{title}");
            assert_eq!(window.find("door-parts-yours").label(), Some(if door == Door::Loses { "Yours, would be lost" } else { "Yours" }));
            assert_eq!(window.try_find("door-card-always").is_some(), door == Door::Saves, "no standing permission to lose");
            tab.update(cx, |t, cx| window.focus(t.card_focus.handle(), cx));
            window.render_frame(cx);
            window.press("enter", cx);
        })
        .expect("the test window is open");
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, _| t.approval_answer()), Some(key_answers), "{statement}");
    }
    // Allow on the rollback's card is a click.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| t.ask_door("rollback", "r", None, Some("Qa21Bot"), None, door_ask(Door::Loses, "rollback"), window, cx).expect("the card waits"));
        window.render_frame(cx);
        window.click("door-card-allow", cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.approval_answer()), Some(ApprovalAnswer::Run));
}

/// What `by` holds of `n` counted changes.
fn stake(by: jnana_db::Party, n: usize) -> jnana_db::Stake {
    let write = jnana_db::Counted { sql: "update orders set status = 'x'".into(), by: Some(by.clone()), released: false, rows: 1 };
    jnana_db::Stake { by, writes: vec![write; n], uncounted: false, locked: false, setting: false }
}

fn ravibot() -> jnana_db::Party {
    jnana_db::Party::Agent(jnana_db::AgentParty { key: "k".into(), name: "RaviBot".into() })
}

/// T96: the bar stands while the user and an agent are both in the
/// transaction, with whose each change is; what can't be counted is said.
#[gpui_kit::test]
fn t96_the_bar_counts_each_s_changes_apart(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let mut unsure = vec![stake(jnana_db::Party::You, 2), stake(ravibot(), 1)];
    unsure[0].uncounted = true;
    for (parts, said) in [
        (vec![stake(jnana_db::Party::You, 2), stake(ravibot(), 1)], vec!["3 changes not committed on", "2 yours, 1 RaviBot’s", "Commit saves them all, Roll back undoes them all."]),
        (vec![stake(jnana_db::Party::You, 2)], vec!["2 changes not committed on", "both yours", "Commit saves them, Roll back undoes them."]),
        (unsure, vec!["Not committed on", "2 changes of yours, 1 of RaviBot’s", "Whether it holds more isn’t known."]),
    ] {
        cx.update(|cx| tab.update(cx, |t, cx| {
            t.simulate_shared_txn(Some(parts));
            cx.notify();
        }));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let bar = window.find("terminal").label().map(str::to_string).unwrap_or_default();
            assert!(said.iter().all(|s| bar.contains(s)), "{bar}");
        })
        .expect("the window is open");
    }
}

/// T70 and T72: an agent's statement that ended the user's transaction is
/// said at once, with their statements to run again.
#[gpui_kit::test]
fn t70_t72_an_end_unasked_is_said_with_what_to_run_again(cx: &mut TestAppContext) {
    let (_window, tab) = open_tab(cx);
    for (how, said) in [
        (jnana_db::EndedHow::RolledBack, "rolled back the whole transaction in RaviBot’s UPDATE: your 2 changes are lost."),
        (jnana_db::EndedHow::Program, "Jnana can’t tell whether they were saved or lost."),
    ] {
        let ended = jnana_db::AgentEnded {
            agent: "RaviBot".into(),
            statement: "update orders set status = 'y'".into(),
            how,
            yours: vec!["delete from refunds where id = 3".into(), "update t set a = 1;".into()],
        };
        tab.update(cx, |t, cx| t.tell_agent_ended(ended, cx));
        tab.read_with(cx, |t, _| {
            let lines: Vec<&str> = t.collab.answers.iter().map(|(_, line)| line.text.as_str()).collect();
            assert!(lines.iter().any(|l| l.contains(said)), "{lines:?}");
            assert!(lines.iter().any(|l| *l == "To run again:\ndelete from refunds where id = 3;\nupdate t set a = 1;"), "{lines:?}");
        });
    }
}

/// A card that comes while the user types leaves their focus and words where
/// they are and takes none of their keys; after a click on it, ↵ allows.
#[gpui_kit::test]
fn a_card_that_comes_mid_word_takes_no_key_until_clicked(cx: &mut TestAppContext) {
    use gpui_kit::Focusable as _;
    let (window, tab) = open_tab(cx);
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| t.focus_prompt(window, cx));
        window.render_frame(cx);
        window.input("sel", cx);
        tab.update(cx, |t, cx| {
            t.ask_approval("delete from t where id = 9;", "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("the card waits");
        });
        window.render_frame(cx);
        assert!(tab.read(cx).editor.read(cx).focus_handle(cx).contains_focused(window, cx), "the focus stays in the prompt");
        assert_eq!(tab.read(cx).input(cx), "sel", "and so do the words");
        window.input("ect", cx);
        for key in ["enter", "secondary-enter", "escape"] {
            window.press(key, cx);
            window.render_frame(cx);
        }
    })
    .expect("the test window is open");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.card_waits() && t.approval_answer().is_none()), "a key typed at the prompt answered the card");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("approval-commit-words", cx);
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.approval_answer()), Some(ApprovalAnswer::Run));
}

/// Esc denies only with the keyboard on the card.
#[gpui_kit::test]
fn esc_denies_only_from_the_card(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.ask_approval("delete from t where id = 9;", "r", None, ApprovalKind::Real { commits: false }, None, Some("Qa21Bot"), window, cx).expect("the card waits");
        });
        window.render_frame(cx);
        window.click("approval-commit-words", cx);
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.approval_answer()), Some(ApprovalAnswer::DontRun));
}

/// An agent's statement put in the prompt runs on ↵ only once the user has
/// clicked there, and is never put over words of theirs.
#[gpui_kit::test]
fn an_asked_statement_takes_no_enter_until_the_user_clicks(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let sql = "update orders set status = 'paid' where id = 7;";
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| t.focus_prompt(window, cx));
        window.render_frame(cx);
        window.input("sel", cx);
        tab.update(cx, |t, cx| {
            let refused = t.ask_to_run(sql, "Mark paid", "r", None, Some("Qa21Bot"), window, cx);
            assert!(refused.is_err_and(|why| why.contains("unfinished input")), "never over the user's words");
            assert_eq!(t.input(cx), "sel");
            t.set_input("", window, cx);
            t.ask_to_run(sql, "Mark paid", "r", None, Some("Qa21Bot"), window, cx).expect("the ask is in the prompt");
        });
        window.render_frame(cx);
        // Unfinished now, so a ↵ that counted would break the line.
        window.input(" and", cx);
        let typed = tab.read(cx).input(cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert_eq!(tab.read(cx).input(cx), typed, "the first ↵ does nothing");
        window.click("terminal-prompt-line", cx);
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert_ne!(tab.read(cx).input(cx), typed, "after the click it is theirs");
    })
    .expect("the test window is open");
}

/// A lab.cart_lines-shaped result: `rows` rows of 12 columns (ids,
/// numbers, a bool, jsonb, text, timestamps) as Postgres sends them.
fn cart_lines(rows: usize) -> jnana_db::StatementResult {
    use jnana_db::{Column, Outcome, ResultSet, StatementKind, StatementResult};
    let columns = vec![
        Column::new("id", "int8"),
        Column::new("cart_id", "int8"),
        Column::new("item_id", "int8"),
        Column::new("sort_order", "int2"),
        Column::new("qty", "int2"),
        Column::new("unit_price", "numeric"),
        Column::new("line_total", "numeric"),
        Column::new("gift_wrap", "bool"),
        Column::new("options", "jsonb"),
        Column::new("note", "text"),
        Column::new("added_at", "timestamptz"),
        Column::new("updated_at", "timestamp"),
    ];
    let mut cells: Vec<Option<Box<str>>> = Vec::with_capacity(rows * columns.len());
    for i in 0..rows {
        let row = [
            Some(format!("{}", i + 1)),
            Some(format!("{}", 1 + i / 7)),
            Some(format!("{}", 1 + (i * 37) % 900)),
            Some(format!("{}", i % 7)),
            Some(format!("{}", 1 + i % 5)),
            Some(format!("{}.{:02}", 3 + i % 90, i % 100)),
            Some(format!("{}.{:02}", 9 + i % 400, i % 100)),
            Some(if i % 3 == 0 { "t" } else { "f" }.to_string()),
            (i % 4 != 0).then(|| format!("{{\"size\": \"M\", \"color\": \"c{}\", \"engraving\": \"for line {i}\", \"tags\": [\"a\", \"b\", \"c\"]}}", i % 11)),
            (i % 5 != 0).then(|| format!("Leave at the side door, ring twice · line {i} · deliver after 5 pm")),
            Some(format!("2026-11-{:02} 10:{:02}:{:02}.123456+00", 1 + i % 28, i % 60, (i * 7) % 60)),
            (i % 2 == 0).then(|| format!("2026-12-{:02} 08:{:02}:{:02}.5", 1 + i % 28, i % 60, (i * 3) % 60)),
        ];
        cells.extend(row.into_iter().map(|c| c.map(String::into_boxed_str)));
    }
    StatementResult {
        sql: "select * from lab.cart_lines;".into(),
        outcome: Outcome::Rows(ResultSet { columns, cells, truncated: false }),
        elapsed: std::time::Duration::from_millis(40),
        error_kind: None,
        note: None,
        kind: StatementKind::Read,
        warnings: 0,
        sent: None,
    }
}

/// Run 8: `select * from lab.cart_lines` (7,000 rows) said 40 ms and
/// took 20–30 s. What the terminal does with the rows once they are
/// here: format and keep them, then draw the block (and draw again,
/// as each tick does), each well under a second.
#[gpui_kit::test]
fn a_7000_row_result_is_taken_and_drawn_quickly(cx: &mut TestAppContext) {
    use std::time::Instant;
    let (window, tab) = open_tab(cx);
    let result = cart_lines(7000);
    let mut took: Vec<(&str, std::time::Duration)> = Vec::new();
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            let mut b = Block::new(1, "shop=#".into(), "select * from lab.cart_lines;".into());
            b.mark = Mark::Running;
            t.blocks.push(b);
            t.next_block = 2;
            let at = Instant::now();
            let formatted = t.console.format_lines(&result, false);
            took.push(("format", at.elapsed()));
            drop(formatted);
            let at = Instant::now();
            let (lines, mark, _) = t.take_result(1, &result, false, false, cx);
            took.push(("take", at.elapsed()));
            let at = Instant::now();
            t.push_lines(1, lines, mark, cx);
            took.push(("push", at.elapsed()));
        });
        let at = Instant::now();
        window.render_frame(cx);
        took.push(("first frame", at.elapsed()));
        let at = Instant::now();
        for _ in 0..5 {
            window.refresh();
            window.render_frame(cx);
        }
        took.push(("5 frames", at.elapsed()));
        tab.update(cx, |t, cx| {
            let at = Instant::now();
            let id = t.blocks.last().map(|b| b.id).unwrap_or_default();
            t.end_block(id, Mark::Ok, cx);
            took.push(("end", at.elapsed()));
            let at = Instant::now();
            let _ = t.blocks.last().map(|b| b.output_text());
            took.push(("output text", at.elapsed()));
        });
        let at = Instant::now();
        window.render_frame(cx);
        took.push(("ended frame", at.elapsed()));
    })
    .expect("the test window is open");
    // Measured 16 Dec (debug build): format 79 ms · take 73 ms · first
    // frame 78 ms · 5 frames 37 ms · end 248 ms. Generous bounds: a
    // regression to per-row work shows as seconds.
    let words = took.iter().map(|(w, d)| format!("{w} {} ms", d.as_millis())).collect::<Vec<_>>().join(" · ");
    assert!(took.iter().all(|(_, d)| *d < std::time::Duration::from_secs(3)), "too slow: {words}");
}

/// Run 8: a run's time is what the user waited (↵ to the last line),
/// never only the server's; the server's time is kept, and the
/// tooltip says where the rest went.
#[gpui_kit::test]
fn a_run_s_time_is_the_wait_with_the_server_s_in_its_tooltip(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    tab.update(cx, |t, cx| {
        let mut b = Block::new(1, "shop=#".into(), "select * from lab.cart_lines;".into());
        b.mark = Mark::Running;
        // A block with no statement shows no time, as it ran nothing.
        b.statements = vec![b.input.clone()];
        t.blocks.push(b);
        t.next_block = 2;
        t.start_running(1, gpui_kit::Task::ready(()), cx);
        let r = t.running.as_mut().expect("running");
        // As if ↵ was 24.3 s ago, sent at once, answered 24.18 s later.
        r.started -= std::time::Duration::from_millis(24_300);
        r.sent = Some(r.started + std::time::Duration::from_millis(5));
        r.server = Some(std::time::Duration::from_millis(40));
        r.answered = std::time::Duration::from_millis(24_180);
        r.rows = 7000;
        let running = t.running.take().expect("running");
        t.stamp_times(&running);
        t.end_block(1, Mark::Ok, cx);
        let b = t.blocks.last().expect("the block");
        assert!(b.elapsed >= std::time::Duration::from_millis(24_300), "the wait, not 40 ms: {:?}", b.elapsed);
        assert_eq!(b.server, Some(std::time::Duration::from_millis(40)));
        assert_eq!(b.took.as_deref(), Some("40 ms on the server · 24.1 s between send and answer, not measured further"));
    });
    let time = ElementId::NamedInteger("terminal-block-time".into(), 1);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(time).label(), Some("40 ms on the server · 24.1 s between send and answer, not measured further"), "the time node's label");
    })
    .expect("the test window is open");
}

/// Run 8: saving a terminal with a 7,000-row block. Before: the whole
/// file was written on the UI thread at every block end. Now a block
/// end only schedules a save; saves within 500 ms make one write,
/// copied on the UI thread and written in the background; close and
/// quit write at once; a forgotten file never comes back.
#[gpui_kit::test]
fn saving_is_debounced_and_off_the_ui_thread(cx: &mut TestAppContext) {
    use std::time::Instant;
    let (window, tab) = open_tab(cx);
    let result = cart_lines(7000);
    let mut took: Vec<(&str, std::time::Duration)> = Vec::new();
    let file = cx.update(|cx| crate::store::file(tab.read(cx).id, cx));
    cx.update_window(window, |_, _, cx| {
        tab.update(cx, |t, cx| {
            let mut b = Block::new(1, "shop=#".into(), "select * from lab.cart_lines;".into());
            b.mark = Mark::Running;
            t.blocks.push(b);
            t.next_block = 2;
            let (lines, mark, _) = t.take_result(1, &result, false, false, cx);
            t.push_lines(1, lines, mark, cx);
            if let Some(b) = t.blocks.last_mut() {
                b.mark = Mark::Ok;
            }
            // Before: the old synchronous save, as every block end did.
            let at = Instant::now();
            crate::store::save(t.id, &t.blocks, &t.recall, Some(&t.cwd), Some(t.console.snapshot()), crate::store::Display { colour_results: t.colour_results }, cx);
            took.push(("sync save (before)", at.elapsed()));
            let _ = std::fs::remove_file(&file);
            // After: a block end's save only schedules one.
            let at = Instant::now();
            t.save(cx);
            t.save(cx);
            took.push(("save x2 (after, UI thread)", at.elapsed()));
            assert!(t.save_due.is_some(), "one save waits out the debounce");
            let at = Instant::now();
            t.write_saved(false, cx);
            took.push(("due write: copy on the UI thread", at.elapsed()));
        });
    })
    .expect("the test window is open");
    cx.run_until_parked();
    assert!(file.exists(), "written in the background");
    // Coalescing: two saves, one write when the debounce ends.
    let _ = std::fs::remove_file(&file);
    tab.update(cx, |t, cx| {
        t.save(cx);
        t.save(cx);
    });
    assert!(!file.exists(), "nothing yet");
    cx.executor().advance_clock(super::super::SAVE_AFTER);
    cx.run_until_parked();
    assert!(file.exists(), "written once the debounce ends");
    // Close keeps it at once; forgetting wins over a save still due.
    tab.update(cx, |t, cx| {
        t.save(cx);
        t.forget(cx);
    });
    cx.executor().advance_clock(super::super::SAVE_AFTER);
    cx.run_until_parked();
    assert!(!file.exists(), "a forgotten terminal's file never comes back");
    let at = Instant::now();
    tab.update(cx, |t, cx| t.close(true, cx));
    took.push(("close (written at once)", at.elapsed()));
    assert!(file.exists(), "close writes before it returns");
    // Measured 16 Dec (debug build, one 7,000-row block): the old
    // synchronous save 256 ms on the UI thread at every block end; now
    // 0 ms to schedule and 5 ms to copy when due, the write elsewhere.
    // Close still writes at once (236 ms).
    let words = took.iter().map(|(w, d)| format!("{w} {} ms", d.as_millis())).collect::<Vec<_>>().join(" · ");
    assert!(took[1].1 < std::time::Duration::from_millis(50) && took[2].1 < std::time::Duration::from_millis(150), "the UI thread's part stays small: {words}");
}

/// Adds a finished block of `rows` cart_lines rows to `t`.
fn push_result(t: &mut TerminalTab, rows: usize, cx: &mut gpui_kit::Context<TerminalTab>) {
    push_answer(t, &cart_lines(rows), cx);
}

/// Adds a finished block that ran `result`'s statement; its id.
fn push_answer(t: &mut TerminalTab, result: &jnana_db::StatementResult, cx: &mut gpui_kit::Context<TerminalTab>) -> u64 {
    let id = t.next_block;
    t.next_block += 1;
    let mut b = Block::new(id, "shop=#".into(), result.sql.clone());
    b.mark = Mark::Running;
    t.blocks.push(b);
    let (lines, mark, _) = t.take_result(id, result, false, false, cx);
    t.push_lines(id, lines, mark, cx);
    if let Some(b) = t.blocks.iter_mut().find(|b| b.id == id) {
        b.mark = Mark::Ok;
        b.finished = Some(chrono::Local::now());
    }
    id
}

/// Installs a stand-in for the app's results grid (this crate cannot name
/// the real one): a header 40 px tall over 30 px rows, nothing drawn in it.
/// The real grid under the same line is asked in `crates/app/tests/terminal.rs`.
fn install_grid(cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::grid_host::ResultGridFactory::new(|_, _, _| {
            crate::grid_host::MountedGrid::new(|| gpui_kit::IntoElement::into_any_element(gpui_kit::div()), |_| px(40.), px(30.), || px(0.))
        })
        .install(cx)
    });
}

/// What a block's result shows in one frame.
struct ResultShown {
    /// The result bar's label.
    bar: Option<String>,
    /// The grid box's label and bounds.
    grid: Option<(String, Bounds<gpui_kit::Pixels>)>,
    /// The no-rows line's words and bounds.
    empty: Option<(String, Bounds<gpui_kit::Pixels>)>,
    /// Whether the printed result's surface is drawn.
    printed: bool,
    /// The whole block: its bottom edge is the next block's hairline.
    block: Bounds<gpui_kit::Pixels>,
}

fn result_shown(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, id: u64) -> ResultShown {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let numbered = |name: &'static str| ElementId::NamedInteger(name.into(), id);
        ResultShown {
            bar: window.try_find(numbered("terminal-block-result-bar")).map(|e| e.label().unwrap_or_default().to_string()),
            grid: window.try_find(numbered("terminal-block-grid")).map(|e| (e.label().unwrap_or_default().to_string(), e.bounds())),
            // The kit's Label is named by its value.
            empty: window
                .try_find(ElementId::from(gpui_kit::SharedString::from(format!("terminal-block-empty-{id}"))))
                .map(|e| (e.value().unwrap_or_default().to_string(), e.bounds())),
            printed: window.try_find(numbered("terminal-block-x")).is_some(),
            block: window.find(numbered("terminal-block")).bounds(),
        }
    })
    .expect("the test window is open")
}

/// Presses `label` ("Grid" or "Raw") on the topmost switch on screen.
fn press_view(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, label: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let at = window.find_all_by_label(label).into_iter().find(|e| e.visible()).expect("the option").bounds().center();
        window.pointer_move(at, None, cx);
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
}

/// A new result is the client's print ("Raw"); the switch gives the grid for
/// that result alone; a restored terminal keeps the view each block was left
/// with.
#[gpui_kit::test]
fn a_new_result_is_raw_and_a_restored_one_keeps_its_view(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    install_grid(cx);
    let (first, second) = tab.update(cx, |t, cx| {
        t.blocks.clear();
        push_result(t, 3, cx);
        push_result(t, 3, cx);
        cx.notify();
        (t.blocks[0].id, t.blocks[1].id)
    });
    for id in [first, second] {
        let shown = result_shown(cx, window, id);
        assert_eq!(shown.bar.as_deref(), Some("Result bar: 3 rows, shown as Raw"), "a new result");
        assert!(shown.grid.is_none() && shown.printed, "printed, no grid");
    }
    press_view(cx, window, "Grid");
    assert!(result_shown(cx, window, first).grid.is_some(), "the grid, for that result");
    assert!(result_shown(cx, window, second).grid.is_none(), "the other stays Raw");

    let saved = tab.update(cx, |t, cx| {
        t.write_saved(true, cx);
        t.id
    });
    let restored = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1440.), px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| TerminalTab::new(saved, Uuid::new_v4(), true, window, cx))).expect("open the second window")
    });
    let window: gpui_kit::AnyWindowHandle = restored.0.into();
    cx.run_until_parked();
    assert_eq!(result_shown(cx, window, first).bar.as_deref(), Some("Result bar: 3 rows, shown as Grid"));
    assert_eq!(result_shown(cx, window, second).bar.as_deref(), Some("Result bar: 3 rows, shown as Raw"));
}

/// A value of 1 MB in Raw: what is drawn is short (its row, and the others
/// padded to it), the block says so, and Copy as CSV has every character.
#[gpui_kit::test]
fn a_huge_value_is_drawn_short_and_copied_whole(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let value = format!("{{\t{}}}", "x".repeat(1 << 20));
    let mut result = cart_lines(0);
    result.sql = "select id, doc from docs;".into();
    result.outcome = jnana_db::Outcome::Rows(jnana_db::ResultSet {
        columns: vec![jnana_db::Column::new("id", "int8"), jnana_db::Column::new("doc", "jsonb")],
        cells: vec![Some("1".into()), Some(value.as_str().into()), Some("2".into()), Some("{}".into())],
        truncated: false,
    });
    let id = tab.update(cx, |t, cx| {
        t.blocks.clear();
        let id = push_answer(t, &result, cx);
        cx.notify();
        id
    });
    let wide = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            let said = window.find(ElementId::NamedInteger("terminal-block-cut".into(), id)).label().map(str::to_string).unwrap_or_default();
            assert_eq!(said, "Long values end in “…” here. Copy as CSV keeps them whole.");
            tab.read(cx).result_scroll(id).max_offset().x
        })
        .expect("the test window is open");
    assert!(wide < px(20_000.), "500 characters and their padding are drawn, not a megabyte: {wide:?}");
    // TSV, the format a copy starts with, blanks a value's tabs and breaks.
    tab.update(cx, |t, cx| t.set_copy_format(crate::block::CopyFormat::Csv, cx));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(ElementId::from(gpui_kit::SharedString::from(format!("terminal-result-copy-{id}"))), cx);
    })
    .expect("the test window is open");
    let copied = cx.read_from_clipboard().and_then(|item| item.text()).expect("copied");
    assert!(copied.contains(&value), "every character, the tab too: {} bytes copied", copied.len());
}

/// Board `terminal-long-query`: a long query folds, the line that failed
/// stays in sight with its number, and it opens and folds again with its
/// scroll place kept.
#[gpui_kit::test]
fn a_long_query_folds_and_opens(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    // 24 lines: opened, its last line is still in the window.
    let lines: Vec<String> = (1..=23).map(|n| format!("  {n} AS c{n},")).collect();
    let sql = format!("SELECT\n{}", lines.join("\n"));
    let id = tab.update(cx, |t, cx| {
        t.blocks.clear();
        let mut failed = cart_lines(1);
        failed.sql = sql.clone();
        let position = sql.find("c20").expect("line 21") + 1;
        failed.outcome = jnana_db::Outcome::Error(format!("ERROR 42703: column \"c20\" does not exist\nPOSITION: {position}"));
        push_answer(t, &failed, cx)
    });
    cx.run_until_parked();
    let named = |name: &str| ElementId::from(gpui_kit::SharedString::from(format!("{name}-{id}")));
    let (all, less) = (named("terminal-block-statement-all"), named("terminal-block-statement-less"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find(all.clone()).label(), Some("Show all 24 lines of the query (16 more)"));
        assert_eq!(window.find("failed-line").label(), Some("line 21"));
        let top = tab.read(cx).scroll.offset().y;
        window.click(all.clone(), cx);
        window.render_frame(cx);
        assert!(window.try_find(all.clone()).is_none(), "open");
        assert_eq!(window.find(less.clone()).label(), Some("Show fewer lines: the query's first lines"));
        assert_eq!(tab.read(cx).scroll.offset().y, top, "what stood at the top stays");
        window.click(less.clone(), cx);
        window.render_frame(cx);
        assert!(window.try_find(all.clone()).is_some(), "folded again");
    })
    .expect("the test window is open");
}

fn push_table(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>, engine: jnana_db::Engine, columns: [&str; 2], rows: &[[String; 2]]) -> u64 {
    let mut result = cart_lines(0);
    result.sql = "select * from notes;".into();
    result.outcome = jnana_db::Outcome::Rows(jnana_db::ResultSet {
        columns: columns.map(|c| jnana_db::Column::new(c, "text")).to_vec(),
        cells: rows.iter().flatten().map(|v| Some(v.as_str().into())).collect(),
        truncated: false,
    });
    tab.update(cx, |t, cx| {
        t.engine = engine;
        t.console = jnana_db::console::Console::new(engine);
        t.blocks.clear();
        let id = push_answer(t, &result, cx);
        cx.notify();
        id
    })
}

/// What block 0 draws, as text.
fn drawn_text(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>) -> Vec<String> {
    tab.read_with(cx, |t, _| t.blocks[0].shown_lines(usize::MAX).lines.iter().map(|l| l.text.clone()).collect())
}

/// The mysql client makes a column as wide as a value, its line breaks
/// included: a 1 MB log is drawn from its cut form, borders and rows too.
#[gpui_kit::test]
fn a_huge_log_in_a_mysql_table_is_drawn_short(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let log = "a line of the log\n".repeat(60_000);
    push_table(cx, &tab, jnana_db::Engine::MySql, ["id", "log"], &[["1".into(), log.clone()], ["2".into(), "short".into()]]);
    let lines = drawn_text(cx, &tab);
    assert!(lines.iter().all(|l| l.chars().count() < 1_200), "borders and rows as wide as what is drawn");
    assert!(lines.iter().any(|l| l.contains('…')) && lines.iter().any(|l| l.contains("short")), "cut, and no row lost: {}", lines.len());
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("the test window is open");
    assert!(tab.read_with(cx, |t, _| t.blocks[0].output_text().len() > log.len()), "the block keeps every character");
}

/// A SQL*Plus row may start "| ": it is a value, and every row is drawn.
#[gpui_kit::test]
fn a_sqlplus_value_that_starts_with_a_bar_hides_no_row(cx: &mut TestAppContext) {
    let (_, tab) = open_tab(cx);
    let rows: Vec<[String; 2]> = (0..10).map(|i| [format!("| a note {i}"), "x".into()]).collect();
    push_table(cx, &tab, jnana_db::Engine::Oracle, ["NOTE", "B"], &rows);
    let lines = drawn_text(cx, &tab);
    for i in 0..10 {
        assert!(lines.iter().any(|l| l.contains(&format!("| a note {i}"))), "row {i}: {lines:?}");
    }
}

/// An agent's row numbers are the result's rows, whatever lines they print
/// on, and a row nothing on screen lights is told as not shown.
#[gpui_kit::test]
fn an_agents_rows_are_the_results_rows_and_unseen_ones_are_told(cx: &mut TestAppContext) {
    let (_, tab) = open_tab(cx);
    let mut rows: Vec<[String; 2]> = vec![["0".into(), "one\ntwo\nthree".into()]];
    rows.extend((1..=20).map(|i| [i.to_string(), format!("v{i}")]));
    let id = push_table(cx, &tab, jnana_db::Engine::Postgres, ["id", "v"], &rows);
    let lit = |cx: &mut TestAppContext, row: usize| -> Vec<String> {
        tab.read_with(cx, |t, _| {
            let shown = t.blocks[0].shown_lines(usize::MAX);
            let rows = Block::row_lines_in(&shown.lines);
            rows[row].iter().map(|&l| shown.lines[l].text.clone()).collect()
        })
    };
    assert_eq!(lit(cx, 0).len(), 3, "a value of three lines is one row");
    assert!(lit(cx, 1)[0].contains("v1"), "{:?}", lit(cx, 1));
    let unlit = |cx: &mut TestAppContext, rows: Vec<usize>| tab.update(cx, |t, cx| t.annotate(id, Some(rows), None, "Bot", cx)).expect("rows of the result");
    assert_eq!(unlit(cx, vec![1]), None, "on screen");
    assert_eq!(unlit(cx, vec![1, 15]).map(|(rows, _)| rows), Some(vec![15]), "behind Show all");
    assert!(tab.update(cx, |t, cx| t.annotate(id, Some(vec![21]), None, "Bot", cx)).is_err(), "21 rows: 0 to 20");
}

/// With nothing but a blank line between two results, the second one's rows
/// are not the first one's.
#[gpui_kit::test]
fn the_next_results_rows_never_join_a_one_row_result(cx: &mut TestAppContext) {
    let (_, tab) = open_tab(cx);
    let table = |rows: usize| {
        jnana_db::Outcome::Rows(jnana_db::ResultSet {
            columns: vec![jnana_db::Column::new("v", "text")],
            cells: (0..rows).map(|i| Some(format!("v{i}").into())).collect(),
            truncated: false,
        })
    };
    let id = tab.update(cx, |t, cx| {
        t.blocks.clear();
        // No footer to end the first result: only the blank line does.
        t.console.parse("\\pset footer off");
        let mut result = cart_lines(0);
        result.outcome = table(1);
        let id = push_answer(t, &result, cx);
        result.outcome = table(3);
        let (lines, mark, _) = t.take_result(id, &result, false, false, cx);
        t.push_lines(id, std::iter::once(crate::block::Line::out("")).chain(lines).collect(), mark, cx);
        id
    });
    tab.read_with(cx, |t, _| {
        let rows = Block::row_lines_in(&t.blocks[0].lines);
        assert_eq!(rows.iter().map(Vec::len).collect::<Vec<_>>(), [1], "one row of one line");
    });
    let refused = tab.update(cx, |t, cx| t.annotate(id, Some(vec![1]), None, "Bot", cx));
    assert!(refused.is_err_and(|why| why.contains("shows 1 result rows; row 1 is past them")), "refused, truthfully");
}

/// Wide letters beside a long value are drawn once, in their place.
#[gpui_kit::test]
fn wide_letters_beside_a_long_value_are_drawn_once(cx: &mut TestAppContext) {
    let (_, tab) = open_tab(cx);
    push_table(cx, &tab, jnana_db::Engine::Postgres, ["doc", "name"], &[["y".repeat(1 << 20), "東京都".into()], ["z".into(), "東京都".into()]]);
    let lines = drawn_text(cx, &tab);
    let named: Vec<&String> = lines.iter().filter(|l| l.contains('東')).collect();
    assert_eq!(named.len(), 2, "{lines:?}");
    for l in named {
        assert_eq!(l.matches("東京都").count(), 1, "{l}");
        assert!(l.chars().count() < 600, "{l}");
    }
}

/// "Show more" counts the lines that are drawn: after a value of 10,000
/// lines one press shows what is left.
#[gpui_kit::test]
fn show_more_after_a_value_of_many_lines_shows_the_rest(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let mut rows: Vec<[String; 2]> = vec![["0".into(), "a\n".repeat(10_000)]];
    rows.extend((1..=300).map(|i| [i.to_string(), "b".into()]));
    let id = push_table(cx, &tab, jnana_db::Engine::Postgres, ["id", "v"], &rows);
    tab.update(cx, |t, cx| {
        t.expanded_blocks.insert(id);
        cx.notify();
    });
    let total = drawn_text(cx, &tab).len();
    assert!(total > crate::block::PAGE_LINES && total < 2 * crate::block::PAGE_LINES, "five lines of the value, not 10,000: {total}");
    let more = ElementId::NamedInteger("terminal-more".into(), id);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let said = window.find(more.clone()).label().map(str::to_string).unwrap_or_default();
        assert_eq!(said, format!("Show more · {} more lines", total - crate::block::PAGE_LINES));
        window.click(more.clone(), cx);
        window.render_frame(cx);
        assert!(window.try_find(more.clone()).is_none(), "all drawn");
    })
    .expect("the test window is open");
}

/// Boards `terminal-zero-row` and `statement-unit`: a SELECT that matched
/// nothing keeps its grid's header, one row under it that says "No results
/// found" in the middle of the block's width, and the last line with Grid |
/// Raw at its right and no count. Raw drops the grid and the row: its printed
/// result says it.
#[gpui_kit::test]
fn a_result_with_no_rows_says_so_under_its_header(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    install_grid(cx);
    let id = tab.update(cx, |t, cx| {
        t.blocks.clear();
        push_answer(t, &cart_lines(0), cx)
    });
    let near = |a: gpui_kit::Pixels, b: gpui_kit::Pixels| (a - b).abs() <= px(1.);
    press_view(cx, window, "Grid");
    let shown = result_shown(cx, window, id);
    assert_eq!(shown.bar.as_deref(), Some("Result bar: 0 rows, shown as Grid"));
    let (label, grid) = shown.grid.expect("the grid is mounted for its header");
    assert!(label.starts_with("Result grid, 0 rows, columns id, cart_id, "), "{label}");
    assert!(near(grid.size.height, px(40.)), "the box is the header alone: {grid:?}");
    let (words, line) = shown.empty.expect("the line under the header");
    assert_eq!(words, "No results found");
    assert!(near(line.center().x, grid.center().x), "centred on the block: {line:?} under {grid:?}");
    let (above, below) = (line.top() - grid.bottom(), shown.block.bottom() - line.bottom());
    assert!(above >= px(0.) && above < px(8.) && below > px(22.), "in the row under the header, over the last line: {above:?} above, {below:?} below");
    assert!(!shown.printed, "the printed result is Raw's");
    // Raw: the printed result alone, which ends as the client ends it.
    press_view(cx, window, "Raw");
    let raw = result_shown(cx, window, id);
    assert_eq!(raw.bar.as_deref(), Some("Result bar: 0 rows, shown as Raw"));
    assert!(raw.grid.is_none() && raw.empty.is_none(), "no header and no line in Raw");
    assert!(raw.printed, "the printed result is drawn");
    tab.read_with(cx, |t, _| assert!(t.blocks[0].output_text().trim_end().ends_with("(0 rows)"), "{}", t.blocks[0].output_text()));
    // And back.
    press_view(cx, window, "Grid");
    assert!(result_shown(cx, window, id).empty.is_some(), "Grid again: the line is back");
}

/// Only a result with columns and no rows gets the line: one with rows is
/// its bar and grid as before, and a write that changed nothing has no bar,
/// no grid and no line, only the client's "UPDATE 0".
#[gpui_kit::test]
fn rows_and_writes_never_say_no_results_found(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    install_grid(cx);
    let write = jnana_db::StatementResult {
        sql: "update orders set status = 'paid' where id = -1;".into(),
        outcome: jnana_db::Outcome::Affected(0),
        elapsed: std::time::Duration::from_millis(4),
        error_kind: None,
        note: None,
        kind: jnana_db::StatementKind::Write,
        warnings: 0,
        sent: None,
    };
    let (rows, write) = tab.update(cx, |t, cx| {
        t.blocks.clear();
        (push_answer(t, &cart_lines(3), cx), push_answer(t, &write, cx))
    });
    // The write has no switch, so this is the rows' one.
    assert_eq!(result_shown(cx, window, rows).bar.as_deref(), Some("Result bar: 3 rows, shown as Raw"));
    press_view(cx, window, "Grid");
    let shown = result_shown(cx, window, rows);
    assert_eq!(shown.bar.as_deref(), Some("Result bar: 3 rows, shown as Grid"));
    assert!(shown.grid.is_some_and(|(label, _)| label.starts_with("Result grid, 3 rows")), "its grid");
    assert!(shown.empty.is_none(), "it has rows");
    let shown = result_shown(cx, window, write);
    assert!(shown.bar.is_none() && shown.grid.is_none() && shown.empty.is_none(), "a write returns no result to show");
    assert!(shown.printed, "it keeps its own line");
    tab.read_with(cx, |t, _| assert_eq!(t.blocks[1].output_text().trim(), "UPDATE 0"));
}

/// Board `terminal-result-grid`: a finished result of more than ten rows,
/// Raw (the default) or Grid, keeps only its first ten behind the "Show all"
/// button, whether or not a grid is mounted (this harness has no grid
/// factory, so the printed lines stand in); expanding drops the button.
/// A result of ten rows or fewer never has the button. Written, not run.
#[gpui_kit::test]
fn a_result_of_over_ten_rows_always_has_its_show_all_button(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let (long, short) = tab.update(cx, |t, cx| {
        t.blocks.clear();
        push_result(t, 25, cx);
        let long = t.blocks[0].id;
        push_result(t, 10, cx);
        (long, t.blocks[1].id)
    });
    let button = |cx: &mut TestAppContext, id: u64| {
        let name = format!("terminal-block-show-all-{id}");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(ElementId::from(gpui_kit::SharedString::from(name))).is_some()
        })
        .expect("the test window is open")
    };
    assert!(button(cx, long), "25 rows in Raw: the button is drawn");
    assert!(!button(cx, short), "10 rows: no button");
    tab.read_with(cx, |t, _| {
        assert_eq!(t.rows_hidden(&t.blocks[0]), Some(15));
        assert_eq!(t.rows_hidden(&t.blocks[1]), None);
        assert_eq!(t.rows_drawn(long), super::result_grid::RESULT_ROWS, "a grid is mounted with the first ten");
    });
    // The grid is limited the same way.
    tab.update(cx, |t, cx| {
        t.set_show_as(long, crate::block::ShowAs::Grid, cx).expect("it has rows");
    });
    assert!(button(cx, long), "25 rows in Grid: the button is drawn");
    // Expanded: every row, no button, and no way to lose the rows.
    tab.update(cx, |t, cx| {
        t.expanded_blocks.insert(long);
        cx.notify();
    });
    assert!(!button(cx, long), "expanded: the button is gone");
    tab.read_with(cx, |t, _| {
        assert_eq!(t.rows_hidden(&t.blocks[0]), None);
        assert!(t.rows_drawn(long) >= 25, "expanded: all 25 rows are drawn");
    });
}

/// Board `statement-unit`: a result's last line holds "Show all" at its left
/// and the count and Grid | Raw at its right end, on one row; without "Show
/// all", and in Raw, the right part stays there. Pressing the count opens
/// nothing; "Show all" does, and the head then offers "Show less" too.
#[gpui_kit::test]
fn a_results_last_line_keeps_its_places(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    install_grid(cx);
    let (long, short) = tab.update(cx, |t, cx| {
        t.blocks.clear();
        push_result(t, 25, cx);
        push_result(t, 3, cx);
        (t.blocks[0].id, t.blocks[1].id)
    });
    let named = |name: String| ElementId::from(gpui_kit::SharedString::from(name));
    // The line, its count, its switch and its "Show all", if it has one.
    let line = |cx: &mut TestAppContext, id: u64| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let bar = window.find(ElementId::NamedInteger("terminal-block-result-bar".into(), id)).bounds();
            let count = window.find(ElementId::NamedInteger("terminal-block-result-count".into(), id)).bounds();
            let switch = window.find(named(format!("terminal-block-result-view-{id}-value"))).bounds();
            let all = window.try_find(named(format!("terminal-block-show-all-{id}"))).map(|e| e.bounds());
            (bar, count, switch, all)
        })
        .expect("the test window is open")
    };
    let near = |a: gpui_kit::Pixels, b: gpui_kit::Pixels| (a - b).abs() <= px(1.);
    let placed = |cx: &mut TestAppContext, id: u64, opens: bool| {
        let (bar, count, switch, all) = line(cx, id);
        assert!(near(switch.right(), bar.right()), "{id}: the switch ends the line: {switch:?} in {bar:?}");
        assert!(near(count.center().y, switch.center().y) && count.right() <= switch.left(), "{id}: the count beside it");
        assert_eq!(all.is_some(), opens, "{id}");
        if let Some(all) = all {
            assert!(near(all.left(), bar.left()) && near(all.center().y, switch.center().y), "{id}: Show all at the left of the same row");
        }
    };
    // Raw, as they start.
    placed(cx, long, true);
    placed(cx, short, false);
    tab.update(cx, |t, cx| {
        for id in [long, short] {
            t.set_show_as(id, crate::block::ShowAs::Grid, cx).expect("it has rows");
        }
    });
    placed(cx, long, true);
    placed(cx, short, false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(ElementId::NamedInteger("terminal-block-result-count".into(), long), cx);
    })
    .expect("the test window is open");
    assert!(tab.read_with(cx, |t, _| t.expanded_blocks.is_empty()), "the right part opens nothing");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(named(format!("terminal-block-show-all-{long}")), cx);
        window.render_frame(cx);
        assert!(window.try_find(named(format!("terminal-block-result-view-{long}-less"))).is_some(), "on the head");
        assert!(window.try_find(named(format!("terminal-block-show-less-{long}"))).is_some(), "and at the left of the last line");
    })
    .expect("the test window is open");
}

/// Board `result-collapse`: an opened result folds back from its foot (its
/// head comes to the top) and from its bar (nothing scrolls); the "Show all"
/// line takes the focus and Enter opens it again. A short result has neither
/// line. Written, not run.
#[gpui_kit::test]
fn an_opened_result_in_the_terminal_folds_back(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    install_grid(cx);
    let (target, short) = tab.update(cx, |t, cx| {
        t.blocks.clear();
        push_result(t, 25, cx);
        push_result(t, 100, cx);
        let target = t.blocks[1].id;
        push_result(t, 3, cx);
        let short = t.blocks[2].id;
        // More than a view after it, so its head can reach the top.
        for _ in 0..4 {
            push_result(t, 25, cx);
        }
        cx.notify();
        (target, short)
    });
    let draw = |cx: &mut TestAppContext| {
        for _ in 0..3 {
            tab.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.simulate_next_frame(cx);
            })
            .expect("the test window is open");
        }
    };
    let part = |name: &str, id: u64| ElementId::from(gpui_kit::SharedString::from(format!("terminal-block-{name}-{id}")));
    let bar_less = || ElementId::from(gpui_kit::SharedString::from(format!("terminal-block-result-view-{target}-less")));
    let there = |cx: &mut TestAppContext, id: ElementId| cx.update_window(window, |_, window, _| window.try_find(id).is_some()).expect("the test window is open");
    let click = |cx: &mut TestAppContext, id: ElementId| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .expect("the test window is open");
        draw(cx);
    };
    // Where the block's head is on screen, and the view's top and bottom.
    let place = |cx: &mut TestAppContext| {
        tab.read_with(cx, |t, _| {
            let item = t.block_items.iter().find(|(id, _)| *id == target).expect("the block").1;
            let (b, view, y) = (t.scroll.bounds_for_item(item).expect("its bounds"), t.scroll.bounds(), t.scroll.offset().y);
            (b.top() + y, b.bottom() + y, view.top(), view.bottom())
        })
    };
    // The block's head, or its foot, at the view's.
    let scroll_to = |cx: &mut TestAppContext, foot: bool| {
        draw(cx);
        let (head, end, top, bottom) = place(cx);
        tab.update(cx, |t, cx| {
            let y = t.scroll.offset().y + if foot { bottom - end } else { top - head };
            t.scroll.set_offset(gpui_kit::point(px(0.), y));
            cx.notify();
        });
        draw(cx);
    };

    scroll_to(cx, false);
    assert!(!there(cx, part("show-less", target)) && !there(cx, bar_less()), "folded: nothing to fold");
    assert!(!there(cx, part("show-all", short)) && !there(cx, part("show-less", short)), "three rows: neither");
    click(cx, part("show-all", target));
    assert!(tab.read_with(cx, |t, _| t.expanded_blocks.contains(&target)));

    // From the foot, with the head above the view.
    scroll_to(cx, true);
    let (head, _, top, _) = place(cx);
    assert!(head < top, "the head is above the view");
    click(cx, part("show-less", target));
    let (head, _, top, _) = place(cx);
    assert!((head - top).abs() <= px(1.), "the head comes to the top: {head:?} {top:?}");
    tab.read_with(cx, |t, _| {
        assert!(!t.expanded_blocks.contains(&target));
        assert_eq!(t.blocks[1].table.as_ref().map(|t| t.rows.len()), Some(100), "no row dropped");
    });
    cx.update_window(window, |_, window, cx| {
        assert!(tab.read(cx).fold_focus.is_focused(window), "the focus is on Show all");
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .expect("the test window is open");
    draw(cx);
    assert!(tab.read_with(cx, |t, _| t.expanded_blocks.contains(&target)), "Enter opens it again");

    // From the bar, nothing scrolls.
    scroll_to(cx, false);
    let before = tab.read_with(cx, |t, _| t.scroll.offset().y);
    click(cx, bar_less());
    assert!(tab.read_with(cx, |t, _| !t.expanded_blocks.contains(&target)));
    assert_eq!(tab.read_with(cx, |t, _| t.scroll.offset().y), before, "nothing scrolls");

    // The block's menu offers the one that applies.
    let menu_says = |cx: &mut TestAppContext, label: &'static str| {
        let said = cx
            .update_window(window, |_, window, cx| {
                tab.update(cx, |t, cx| t.open_copy_menu(1, None, window, cx));
                window.render_frame(cx);
                // The menu's own item: the result's bar says "Show less" too.
                let said = window.find_all_by_role(gpui_kit::Role::MenuItem).iter().any(|item| item.label() == Some(label));
                window.press("escape", cx);
                said
            })
            .expect("the test window is open");
        draw(cx);
        said
    };
    assert!(menu_says(cx, "Show all rows"));
    tab.update(cx, |t, cx| t.expand_result(target, cx));
    draw(cx);
    assert!(menu_says(cx, "Show less"));
}

/// A printed result opened with "Show more" folds back to its first lines.
/// Written, not run.
#[gpui_kit::test]
fn a_printed_result_folds_back_to_its_first_lines(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let id = tab.update(cx, |t, cx| {
        t.blocks.clear();
        push_result(t, 500, cx);
        // No table: printed lines alone, paged.
        t.blocks[0].table = None;
        cx.notify();
        t.blocks[0].id
    });
    let less = ElementId::from(gpui_kit::SharedString::from(format!("terminal-block-show-less-{id}")));
    let draw = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("the test window is open");
    };
    let there = |cx: &mut TestAppContext, id: ElementId| cx.update_window(window, |_, window, _| window.try_find(id).is_some()).expect("the test window is open");
    draw(cx);
    assert!(!there(cx, less.clone()), "not opened: no Show less");
    tab.update(cx, |t, cx| {
        t.blocks[0].show_more();
        cx.notify();
    });
    draw(cx);
    assert!(there(cx, less.clone()));
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.fold_result(id, true, window, cx))).expect("the test window is open");
    draw(cx);
    tab.read_with(cx, |t, _| assert_eq!(t.blocks[0].shown, crate::block::PAGE_LINES));
    assert!(!there(cx, less.clone()));
}

/// The "Show all" button says exactly what the grid will draw: 25 and 500
/// rows are shown whole; 1,200 shows 500 and names the 700 it does not
/// draw. Written, not run.
#[gpui_kit::test]
fn show_all_never_promises_rows_the_grid_will_not_draw(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let ids = tab.update(cx, |t, cx| {
        t.blocks.clear();
        [25usize, 500, 1200]
            .map(|rows| {
                push_result(t, rows, cx);
                t.blocks.last().expect("the block").id
            })
            .to_vec()
    });
    // The grid's words; Raw prints every line and says "all".
    let label_of = |cx: &mut TestAppContext, id: u64| {
        let name = ElementId::from(gpui_kit::SharedString::from(format!("terminal-block-show-all-{id}")));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(name).label().map(str::to_string).unwrap_or_default()
        })
        .expect("the test window is open")
    };
    assert_eq!(label_of(cx, ids[2]), "Show all 1200 rows (1190 more)", "Raw, as it starts");
    tab.update(cx, |t, cx| {
        for &id in &ids {
            t.set_show_as(id, crate::block::ShowAs::Grid, cx).expect("it has rows");
        }
    });
    let label = |cx: &mut TestAppContext, id: u64| {
        let name = ElementId::from(gpui_kit::SharedString::from(format!("terminal-block-show-all-{id}")));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(name).label().map(str::to_string).unwrap_or_default()
        })
        .expect("the test window is open")
    };
    assert_eq!(label(cx, ids[0]), "Show all 25 rows (15 more)");
    assert_eq!(label(cx, ids[1]), "Show all 500 rows (490 more)");
    let big = label(cx, ids[2]);
    assert!(big.starts_with("Show 500 of 1200 rows (490 more)"), "{big}");
    assert!(big.contains("the other 700 are not shown here"), "{big}");
    tab.read_with(cx, |t, _| {
        assert_eq!(t.rows_drawn(ids[2]), super::result_grid::RESULT_ROWS, "before the click: ten");
    });
    tab.update(cx, |t, _| {
        t.expanded_blocks.insert(ids[2]);
    });
    tab.read_with(cx, |t, _| assert_eq!(t.rows_drawn(ids[2]), 500, "after the click: 500, never 1,200"));
}

/// A result of over 500 rows always says what is not shown: before "Show
/// all" through the button's words, after it through the line under the
/// grid, whether or not a grid is mounted. Written, not run.
#[gpui_kit::test]
fn a_result_over_the_limit_always_says_which_rows_are_not_shown(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let id = tab.update(cx, |t, cx| {
        t.blocks.clear();
        push_result(t, 1200, cx);
        let id = t.blocks[0].id;
        // Only the grid stops at 500 rows.
        t.set_show_as(id, crate::block::ShowAs::Grid, cx).expect("it has rows");
        id
    });
    let label = |cx: &mut TestAppContext, name: String| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(ElementId::from(gpui_kit::SharedString::from(name.clone()))).map(|_| ())
        })
        .expect("the test window is open")
        .is_some()
    };
    // Not expanded: the button, no cut line.
    assert!(label(cx, format!("terminal-block-show-all-{id}")));
    tab.read_with(cx, |t, _| assert!(!t.expanded_blocks.contains(&id), "no cut line before Show all"));
    tab.read_with(cx, |t, _| assert_eq!(t.rows_cut(&t.blocks[0]), None));
    // Expanded: no button, the line says 500 of 1200 and the 700 left out.
    tab.update(cx, |t, cx| {
        t.expanded_blocks.insert(id);
        cx.notify();
    });
    assert!(!label(cx, format!("terminal-block-show-all-{id}")));
    tab.read_with(cx, |t, _| {
        assert_eq!(t.rows_cut(&t.blocks[0]), Some(700));
        assert_eq!(t.rows_drawn(id), super::result_grid::SHOW_ALL_LIMIT);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let said = window.find(ElementId::NamedInteger("terminal-block-capped".into(), id)).label().map(str::to_string).unwrap_or_default();
        assert!(said.starts_with("Showing the first 500 of 1200 rows; the other 700 are not shown here"), "{said}");
    })
    .expect("the test window is open");
}

/// Average time of `n` frames, each a fresh render of the whole tab;
/// then the one frame the last render asked for, if it asked (the
/// platform delivers it right after: a spacer found on screen asks).
fn frames(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, n: u32) -> std::time::Duration {
    let took = cx
        .update_window(window, |_, window, cx| {
            let at = std::time::Instant::now();
            for _ in 0..n {
                window.refresh();
                window.render_frame(cx);
            }
            at.elapsed() / n
        })
        .expect("the test window is open");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        // At most one: never a loop of frames.
        if window.simulate_next_frame(cx) > 0 {
            window.render_frame(cx);
        }
    })
    .expect("the test window is open");
    took
}

/// Run 10: whether the last frame asked for another (a spacer found on
/// screen): settled, it asks for none.
fn asks_for_a_frame(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>) -> bool {
    tab.read_with(cx, |t, _| !t.spacers_seen.borrow().is_empty())
}

/// Run 9: an agent's 7,000-row select pegged the app at 100% CPU (every
/// frame laid out every block, scanned every line, parsed every
/// statement). A frame of a transcript with big results costs what the
/// blocks in view cost: a 7,000- or 50,000-row block about as much as a
/// 50-row one, and blocks out of view almost nothing. Idle, nothing
/// asks for frames.
#[gpui_kit::test]
fn big_results_draw_in_a_frame_s_budget(cx: &mut TestAppContext) {
    let mut took: Vec<(String, std::time::Duration)> = Vec::new();
    let (window, tab) = open_tab(cx);
    // One block: 50 rows, then 7,000, then 50,000.
    for rows in [50usize, 7000, 50_000] {
        tab.update(cx, |t, cx| {
            t.blocks.clear();
            push_result(t, rows, cx);
        });
        frames(cx, window, 2);
        took.push((format!("1 block of {rows}"), frames(cx, window, 10)));
    }
    // A long transcript: 12 blocks of 7,000 rows and one of 50,000.
    tab.update(cx, |t, cx| {
        t.blocks.clear();
        for _ in 0..12 {
            push_result(t, 7000, cx);
        }
        push_result(t, 50_000, cx);
    });
    tab.update(cx, |t, _| t.draw_all_blocks = true);
    frames(cx, window, 2);
    took.push(("13 blocks, all drawn (before)".into(), frames(cx, window, 5)));
    tab.update(cx, |t, _| t.draw_all_blocks = false);
    frames(cx, window, 2);
    let spacers = tab.read_with(cx, |t, _| t.offscreen_spacers().len());
    took.push((format!("13 blocks, {spacers} as spacers (after)"), frames(cx, window, 10)));
    // Idle: no clock, no animation asks for frames.
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        assert!(!t.ticking, "idle: the clock stopped");
        assert!(t.arrival_look().is_none_or(|(_, look)| !look.moving), "idle: nothing moving");
    });
    // Run 10: never a spacer on screen, and settled, no frame asked
    // for: at the foot, mid-scroll, at the top, after appends, after
    // resizes and after a header that changes height.
    let no_blank = |cx: &mut TestAppContext, at: &str| {
        assert_eq!(spacers_in_view(cx, window, &tab), Vec::<u64>::new(), "no spacer on screen {at}");
        assert!(!asks_for_a_frame(cx, &tab), "settled {at}: no frame asked for");
    };
    no_blank(cx, "at the foot");
    let max = tab.read_with(cx, |t, _| t.scroll.max_offset().y);
    tab.update(cx, |t, _| t.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), -max / 2.)));
    took.push(("13 blocks, mid-scroll".into(), frames(cx, window, 5)));
    no_blank(cx, "mid-scroll");
    // Scrolled to the top, the first block is drawn again, the last
    // but one (now far below) is a spacer.
    let (first, last) = tab.read_with(cx, |t, _| (t.blocks[0].id, t.blocks[11].id));
    tab.update(cx, |t, _| t.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.))));
    took.push(("13 blocks, at the top".into(), frames(cx, window, 5)));
    no_blank(cx, "at the top");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let spacer = |id: u64| window.try_find(ElementId::NamedInteger("terminal-block-spacer".into(), id)).is_some();
        assert!(!spacer(first), "in view: drawn");
        assert!(spacer(last), "far out of view: a spacer");
    })
    .expect("the test window is open");
    // Straight back to the foot in one jump.
    tab.update(cx, |t, _| t.reveal_foot());
    frames(cx, window, 1);
    no_blank(cx, "after a jump to the foot");
    // Appends at the foot: small blocks, then a big one.
    for rows in [3usize, 3, 3, 7000] {
        tab.update(cx, |t, cx| {
            push_result(t, rows, cx);
            t.follow(cx);
        });
        frames(cx, window, 1);
        no_blank(cx, &format!("after a {rows}-row append"));
    }
    // Resizes: much shorter, then much taller, then back.
    for h in [300., 1800., 900.] {
        cx.update_window(window, |_, window, _| window.resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(h)))).expect("the test window is open");
        frames(cx, window, 1);
        no_blank(cx, &format!("after a resize to {h} px"));
    }
    // The header changes height: an agent's strip comes and its words
    // change (the viewport shrinks), then it goes.
    tab.update(cx, |t, cx| {
        t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: false }, cx);
        t.set_agent_connected(true, cx);
    });
    frames(cx, window, 1);
    no_blank(cx, "after the agent's strip came");
    tab.update(cx, |t, cx| t.set_agent_hold_words(Some("Qa26Bot is waiting for you to close Preferences".into()), cx));
    frames(cx, window, 1);
    no_blank(cx, "after the strip's words changed");
    tab.update(cx, |t, cx| t.set_agent_connected(false, cx));
    frames(cx, window, 1);
    no_blank(cx, "after the agent's strip went");
    took.push(("17 blocks at the foot, after it all".into(), frames(cx, window, 5)));
    // Measured 16 Dec (debug build, headless): one block of 50 / 7,000
    // / 50,000 rows 2.3 / 4.8 / 4.2 ms a frame; 13 big blocks all drawn
    // 52.3 ms, with the 11 out of view as spacers 8.4 ms. Debug bounds
    // (release is several times faster): 40 ms a frame.
    let words = took.iter().map(|(w, d)| format!("{w}: {:.1} ms", d.as_secs_f64() * 1000.)).collect::<Vec<_>>().join(" · ");
    let ms = |i: usize| took[i].1;
    let budget = std::time::Duration::from_millis(40);
    let small = ms(0);
    for i in [1, 2] {
        assert!(ms(i) < budget && ms(i) < (small * 3).max(small + std::time::Duration::from_millis(10)), "a big block costs a frame about what a small one does: {words}");
    }
    // A big result now shows its first rows, compact, and "Show all", so a
    // block is short, more of them fit in view and fewer are spacers (6 of
    // 13, was 11 when each was drawn tall). Still more than a third are out
    // of view and drawn as spacers.
    assert!(spacers * 3 > 13, "the blocks out of view are spacers: {words}");
    assert!(ms(4) < budget && ms(4) < ms(3), "a long transcript fits a frame: {words}");
    // Wall-clock times in a debug build vary under a loaded workspace run
    // (20 Dec: mid-scroll 21.5 ms against 18.0 ms all drawn, 40 ms budget
    // kept): a place may cost up to half again as much as the all-drawn frame.
    for i in 5..took.len() {
        assert!(ms(i) < budget && ms(i) < ms(3) * 3 / 2, "every place in a long transcript fits a frame: {words}");
    }
    eprintln!("frame times: {words}");
}

/// The blocks drawn as spacers in the last frame that show in the
/// viewport (a blank where a block should be).
fn spacers_in_view(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, tab: &gpui_kit::Entity<TerminalTab>) -> Vec<u64> {
    let ids: Vec<u64> = tab.read_with(cx, |t, _| t.blocks.iter().map(|b| b.id).collect());
    let view = tab.read_with(cx, |t, _| t.scroll.bounds());
    cx.update_window(window, |_, window, _| {
        ids.into_iter()
            .filter(|id| {
                window.try_find(ElementId::NamedInteger("terminal-block-spacer".into(), *id)).is_some_and(|s| {
                    let b = s.bounds();
                    b.bottom() > view.top() && b.top() < view.bottom()
                })
            })
            .collect()
    })
    .expect("the test window is open")
}

/// Adds finished agent blocks `ids` of `lines` output lines each.
fn add_agent_blocks(t: &mut TerminalTab, ids: std::ops::RangeInclusive<u64>, lines: usize) {
    for id in ids {
        let mut b = agent_block(id, None);
        b.lines = (0..lines).map(|i| crate::block::Line::out(format!("row {i} of block {id}"))).collect();
        t.blocks.push(b);
        t.next_block = id + 1;
    }
}

/// Run 10 repro (alpha.16, VisaFeeBot · Terminal 2): about 940 px of
/// blank above the last block at the foot. A block's recorded bounds
/// were compared with the viewport without the scroll offset, so at
/// the foot the blocks in view were spacers; and spacers chosen from
/// the previous frame's positions could show after a jump. Now the
/// bounds are shifted, and a spacer found on screen asks for a frame.
#[gpui_kit::test]
fn a_jump_to_the_foot_never_leaves_blank_blocks(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    tab.update(cx, |t, _| add_agent_blocks(t, 1..=21, 20));
    // At the foot, idle: every block in view is drawn.
    frames(cx, window, 3);
    assert_eq!(spacers_in_view(cx, window, &tab), Vec::<u64>::new(), "settled at the foot");
    // The user goes to the top (⌘↑, a scroll, a link to block 1).
    tab.update(cx, |t, _| t.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.))));
    frames(cx, window, 2);
    // Back to the foot in one step (⌘↓, typing at the prompt, the
    // agent's next block, the tab brought forward): one frame, as an
    // idle terminal draws.
    tab.update(cx, |t, _| t.reveal_foot());
    frames(cx, window, 1);
    let blank = spacers_in_view(cx, window, &tab);
    assert_eq!(blank, Vec::<u64>::new(), "blocks in view drawn as blanks after the jump");
}

/// The space between block `a`'s item and block `b`'s, last frame; None
/// when either has no item or no bounds (nothing was measured, which
/// must fail the caller, never pass as a small gap).
fn gap_between(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>, a: u64, b: u64) -> Option<gpui_kit::Pixels> {
    tab.read_with(cx, |t, _| {
        let item = |id: u64| t.block_items.iter().find(|(i, _)| *i == id).and_then(|(_, ix)| t.scroll.bounds_for_item(*ix));
        Some(item(b)?.top() - item(a)?.bottom())
    })
}

/// Run 10 repro, the user's own steps: an agent appends small blocks
/// one by one while the terminal is at its foot, in front (a frame
/// after each), or behind another tab (no frames until it comes back).
/// Prints where it lands: spacers in view, the gap between the last two.
#[gpui_kit::test]
fn appends_at_the_foot_never_leave_a_gap(cx: &mut TestAppContext) {
    let mut seen = Vec::new();
    let (window, tab) = open_tab(cx);
    for in_front in [true, false] {
        tab.update(cx, |t, _| {
            t.blocks.clear();
            t.block_items.clear();
            add_agent_blocks(t, 1..=15, 6);
        });
        frames(cx, window, 3);
        for id in 16..=21 {
            tab.update(cx, |t, cx| {
                add_agent_blocks(t, id..=id, 6);
                t.follow(cx);
            });
            if in_front {
                frames(cx, window, 1);
            }
        }
        frames(cx, window, 1);
        let blank = spacers_in_view(cx, window, &tab);
        let gap = gap_between(cx, &tab, 20, 21);
        seen.push(format!("{}: spacers in view {blank:?}, gap #20→#21 {gap:?}", if in_front { "in front" } else { "behind" }));
        // None: blocks 20 and 21 have no bounds (the pre-append item
        // map), the regression this test exists for.
        assert!(blank.is_empty() && gap.is_some_and(|g| g < gpui_kit::px(60.)), "{}", seen.join(" | "));
    }
}

/// Run 10 repro: the window grows a lot (or a banner above the
/// transcript goes): blocks a viewport away by the old size come into
/// view as spacers, until the frame they ask for draws them.
#[gpui_kit::test]
fn a_taller_window_never_leaves_blank_blocks(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    tab.update(cx, |t, _| add_agent_blocks(t, 1..=21, 20));
    cx.update_window(window, |_, window, _| window.resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(300.)))).expect("the test window is open");
    frames(cx, window, 3);
    cx.update_window(window, |_, window, _| window.resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(1800.)))).expect("the test window is open");
    frames(cx, window, 1);
    assert_eq!(spacers_in_view(cx, window, &tab), Vec::<u64>::new(), "blocks in view drawn as blanks after the resize");
}

/// Run 9: while the app holds the agent, the strip says what it waits
/// for in the app's words; the held time joins its run's time.
#[gpui_kit::test]
fn a_held_agent_says_so_and_its_run_counts_the_hold(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let words = ElementId::from("terminal-strip-words");
    tab.update(cx, |t, cx| {
        t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: false }, cx);
        t.set_agent_connected(true, cx);
        t.set_agent_hold_words(Some("Qa26Bot is waiting for you to close Preferences".into()), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(words.clone()).label(), Some("Qa26Bot is waiting for you to close Preferences."));
    })
    .expect("the test window is open");
    tab.update(cx, |t, cx| t.set_agent_hold_words(None, cx));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(words.clone()).label().is_some_and(|l| l.contains("is working in this tab")), "back to working");
    })
    .expect("the test window is open");
    tab.update(cx, |t, cx| {
        t.set_agent_held(Some((std::time::Duration::from_millis(7_300), "to close Preferences".into())));
        // What run_as_agent does with it for a real run.
        t.collab.held_launch = t.collab.held_next.take();
        let mut b = agent_block(1, None);
        b.run_by = RunBy::Agent;
        b.mark = Mark::Running;
        t.blocks.push(b);
        t.next_block = 2;
        t.start_running(1, gpui_kit::Task::ready(()), cx);
        let running = t.running.take().expect("running");
        t.stamp_times(&running);
        let b = t.blocks.last().expect("the block");
        assert_eq!(b.held, Some(std::time::Duration::from_millis(7_300)));
        assert!(b.elapsed >= std::time::Duration::from_millis(7_300), "the hold is part of the wait: {:?}", b.elapsed);
        assert_eq!(b.took.as_deref(), Some("7.3 s waiting for you to close Preferences"), "no server time here: the hold alone");
    });
}

/// Starts and ends a run of agent block `id` the way a real run does
/// (`take` of the hold included), returning its stamped block.
fn run_agent_block(t: &mut TerminalTab, id: u64, setup: impl FnOnce(&mut TerminalTab), cx: &mut gpui_kit::Context<TerminalTab>) -> Block {
    let mut b = agent_block(id, None);
    b.run_by = RunBy::Agent;
    b.mark = Mark::Running;
    t.blocks.push(b);
    t.next_block = id + 1;
    t.start_running(id, gpui_kit::Task::ready(()), cx);
    setup(t);
    let running = t.running.take().expect("running");
    t.stamp_times(&running);
    t.blocks.last().cloned().expect("the block")
}

/// The time a statement shows is its own: a later statement never inherits
/// the wait an earlier one had (a card's wait, a hold), and a refused call
/// leaves no hold behind for the next one.
#[gpui_kit::test]
fn a_statement_never_inherits_an_earlier_statements_wait(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    tab.update(cx, |t, cx| {
        t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: false }, cx);
        t.set_agent_connected(true, cx);
        // The write's call was held 27.3 s, then ran with that hold.
        t.set_agent_held(Some((std::time::Duration::from_millis(27_300), "for you to Allow".into())));
        t.collab.held_launch = t.collab.held_next.take();
        let write = run_agent_block(t, 1, |t| t.age_running_for_test(std::time::Duration::from_millis(40)), cx);
        assert_eq!(write.held, Some(std::time::Duration::from_millis(27_300)));
        // The very next statement: its clock starts when it is started.
        let select = run_agent_block(t, 2, |_| {}, cx);
        assert_eq!(select.held, None, "the earlier hold is not carried over");
        assert!(select.elapsed < std::time::Duration::from_secs(1), "its own time only: {:?}", select.elapsed);
        assert_eq!(select.took, None, "nothing waited: nothing to say");
    });
    // A call the terminal refuses never leaves its hold for the next run.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.set_agent_held(Some((std::time::Duration::from_millis(27_300), "for you to Allow".into())));
            assert!(!t.run_as_agent("  ", "r", None, None, window, cx), "an empty statement is refused");
            assert!(t.collab.held_next.is_none(), "the refused call's hold is gone");
            assert!(t.collab.held_launch.is_none());
        })
    })
    .expect("the test window is open");
}

/// A run that waited for its connection names that wait, from its own
/// start, and "before it was sent" is only the rest.
#[gpui_kit::test]
fn a_run_names_its_own_wait_for_the_connection(cx: &mut TestAppContext) {
    let (_window, tab) = open_tab(cx);
    tab.update(cx, |t, cx| {
        let b = run_agent_block(
            t,
            1,
            |t| {
                t.age_running_for_test(std::time::Duration::from_millis(5_200));
                t.add_connecting(1, std::time::Duration::from_millis(5_000));
                if let Some(r) = t.running.as_mut() {
                    r.sent = Some(std::time::Instant::now());
                    r.server = Some(std::time::Duration::from_millis(2));
                }
            },
            cx,
        );
        assert_eq!(b.took.as_deref(), Some("5.0 s waiting for the connection to open · 2 ms on the server"));
    });
}

/// Run 8: an asked statement you changed before Run says so.
#[test]
fn an_edited_ask_says_edited_and_run_by_you() {
    let mut b = Block::new(1, "shop=#".into(), "update t set n = 2 where id = 1;".into());
    b.run_by = RunBy::Assisted;
    b.agent = Some(BlockAgent { name: "Claude Code".into(), reason: "r".into(), step: None, from_history: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: None, display: Some("Qa23Bot".into()), autocommit: None });
    b.finished = None;
    assert_eq!(b.assisted_note().as_deref(), Some("-- written by Qa23Bot · run by you"));
    b.edited = true;
    assert_eq!(b.assisted_note().as_deref(), Some("-- written by Qa23Bot · edited and run by you"));
}

/// Run 8: the Run box's statement changed before Run marks its block
/// edited; run as asked, it is not.
#[gpui_kit::test]
fn a_run_box_statement_you_change_is_marked_edited(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let sql = "update orders set status = 'shipped' where id = 1042;";
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            for edited in [false, true] {
                t.ask_to_run(sql, "Mark it shipped", "r", None, Some("Qa21Bot"), window, cx).expect("the ask is in the prompt");
                // What the prompt holds (its name line included), as is or changed.
                let held = t.input(cx);
                let typed = if edited { held.replace("1042", "1043") } else { held };
                let typed = typed.as_str();
                t.take_ask_for_submit(typed);
                let mut b = Block::new(t.next_block, "shop=#".into(), typed.into());
                t.stamp_block(&mut b);
                t.next_block += 1;
                assert_eq!((b.run_by, b.edited), (RunBy::Assisted, edited), "{typed}");
                // A statement that was run leaves the prompt empty.
                t.set_input("", window, cx);
            }
        });
    })
    .expect("the test window is open");
}

/// Run 8: an Esc that closes a menu cancels nothing. With a statement
/// running (waiting on a lock), Esc in the block's open menu closes the
/// menu; Esc on the tab while the menu is still open closes it too; only
/// an Esc with nothing open cancels the run.
#[gpui_kit::test]
fn esc_that_closes_a_menu_never_cancels_the_run(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            let mut b = agent_block(1, None);
            b.mark = Mark::Running;
            b.finished = None;
            t.blocks.push(b);
            t.next_block = 2;
            t.start_running(1, gpui_kit::Task::ready(()), cx);
            t.open_copy_menu(0, None, window, cx);
        });
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
    tab.read_with(cx, |t, _| assert!(t.running.as_ref().is_some_and(|r| !r.cancelling), "the menu's Esc cancels nothing"));
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            // The menu open while the tab has the keys.
            t.open_copy_menu(0, None, window, cx);
            window.focus(&t.focus, cx);
            t.on_interrupt(&crate::Interrupt, window, cx);
            assert!(t.copy_menu.is_none(), "Esc closes the menu");
            assert!(t.running.as_ref().is_some_and(|r| !r.cancelling), "and only the menu");
            t.on_interrupt(&crate::Interrupt, window, cx);
            assert!(t.running.as_ref().is_none_or(|r| r.cancelling), "nothing open: Esc cancels the run");
        });
    })
    .expect("the test window is open");
}

/// Run 7 (B2): a guest in your terminal comes under its program's name
/// ("Claude Code"); the app gives its registered name, and the card,
/// the struck block, the held-write lines and the block headers say
/// that name, never the program's and never "The agent".
#[gpui_kit::test]
fn a_guest_is_named_by_its_registered_name_everywhere(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let sql = "update orders set status = 'shipped' where id = 1042;";
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            assert_eq!(t.held_write_agent(), "Agent", "no agent known yet: never \"The agent\"");
            t.set_guest_name("Claude Code", Some("Qa23Bot".into()), cx);
            t.ask_approval(sql, "r", None, ApprovalKind::Real { commits: false }, None, Some("Claude Code"), window, cx).expect("the card waits");
            assert_eq!(t.card_agent_shown().as_deref(), Some("Qa23Bot"), "the card's title");
            assert_eq!(t.held_write_agent(), "Qa23Bot");
            t.answer_approval(false, cx);
            let b = t.blocks.last().expect("the denied statement's block");
            let a = b.agent.as_ref().expect("the guest's block");
            assert_eq!((a.name.as_str(), a.shown_name()), ("Claude Code", "Qa23Bot"), "the key stays the program; the block shows the name");
            assert_eq!(t.block_agent_shown(a), "Qa23Bot");
            // A block stamped before the name came shows it too.
            let mut old = a.clone();
            old.display = None;
            assert_eq!(t.block_agent_shown(&old), "Qa23Bot");
            t.set_guest_name("Claude Code", None, cx);
            assert_eq!(t.shown_agent_name("Claude Code"), "Qa23Bot", "forgotten: the latest block's own name");
        });
    })
    .expect("the test window is open");
}

/// Run 7: one click on the card's ▾ opens its menu (Always allow
/// writes), and focus stays off the hidden prompt while the card waits.
#[gpui_kit::test]
fn one_click_on_the_card_s_caret_opens_its_menu(cx: &mut TestAppContext) {
    use gpui_kit::Focusable as _;
    let (window, tab) = open_tab(cx);
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            window.focus(&t.focus, cx);
            t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true }, cx);
            t.ask_approval("delete from t where id = 9;", "r", None, ApprovalKind::Real { commits: false }, None, None, window, cx).expect("the card waits");
        });
        window.render_frame(cx);
        assert!(window.find_all_by_role(gpui_kit::Role::Menu).is_empty(), "closed at first");
        window.within("approval-allow").click("popup", cx);
        window.render_frame(cx);
    })
    .expect("the test window is open");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find_all_by_role(gpui_kit::Role::Menu).len(), 1, "one click opens the menu");
        tab.update(cx, |t, cx| {
            // What the app's bring-forward does: never the hidden prompt.
            t.focus_prompt(window, cx);
            assert!(!t.editor.read(cx).focus_handle(cx).contains_focused(window, cx), "the prompt is hidden: it never takes the keys");
        });
        window.render_frame(cx);
        assert_eq!(window.find_all_by_role(gpui_kit::Role::Menu).len(), 1, "and it stays open");
    })
    .expect("the test window is open");
}

/// Board AN7: ask_to_run's Run box sits under the statement in your
/// prompt (the prompt stays), says "{agent} asks you to run this", and
/// Esc does nothing; its wait ending leaves "Not run · no answer", the
/// statement out of the prompt and the box gone (AN9).
#[gpui_kit::test]
fn the_run_box_waits_under_your_prompt_and_ends_unanswered(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let sql = "update orders set status = 'shipped' where id = 1042;";
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.ask_to_run(sql, "Mark 1042 shipped", "Please make this change yourself", Some(3), Some("Qa21Bot"), window, cx).expect("the ask is in the prompt");
            assert!(t.card_waits());
        });
    })
    .expect("the test window is open");
    assert!(drawn(cx, window, "terminal-run-box"), "the Run box");
    assert!(drawn(cx, window, "terminal-prompt-line"), "the prompt holding the statement stays");
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            window.focus(&t.focus, cx);
            t.on_interrupt(&crate::Interrupt, window, cx);
            assert!(t.ask().is_some(), "Esc does nothing on the Run box");
            assert!(!t.end_request_unanswered("select 1;", window, cx), "not that ask");
            assert!(t.end_request_unanswered(sql, window, cx));
            assert!(t.ask().is_none() && t.input(cx).is_empty(), "the box goes; the statement leaves the prompt");
            assert_eq!(t.take_ask_outcome(), Some(AskOutcome::NoAnswer));
            let b = t.blocks.last().expect("the asked statement's block");
            assert_eq!(b.decided.as_deref(), Some(super::super::approval::NO_ANSWER));
            assert_eq!((b.run_by, b.agent.as_ref().map(|a| a.name.as_str())), (RunBy::Agent, Some("Qa21Bot")));
        });
    })
    .expect("the test window is open");
    assert!(!drawn(cx, window, "terminal-run-box"));
}

/// A restored terminal on no saved connection, in a window of its own
/// (nothing opens, no server): the kit, Jnana and its files set up in a
/// temp folder.
fn open_tab(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<TerminalTab>) {
    static CONFIG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-terminal-ui-tests-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("create a temp folder");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            std::env::set_var("JNANA_NO_SESSION", "1");
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
            std::env::set_var("JNANA_NO_LAUNCH_MERGE", "1");
        }
        dir
    });
    let dir = config.join(format!("tab-{}", Uuid::new_v4().simple()));
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
        crate::init(cx);
        crate::store::set_dir(dir.join("terminals"), cx);
        cx.set_reduce_motion(true);
    });
    // A restored terminal on no saved connection: nothing opens.
    let (window, tab) = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1440.), px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), Uuid::new_v4(), true, window, cx)))
            .expect("open the test window")
    });
    (window.into(), tab)
}

/// Issue 232: with a 5,000-line query opened, a frame (one a key) builds the
/// lines near the view alone, and the transcript keeps its height.
#[gpui_kit::test]
fn a_very_long_opened_query_builds_only_the_lines_near_the_view(cx: &mut TestAppContext) {
    let (window, tab) = open_tab(cx);
    let sql = (0..5000).map(|n| format!("select {n}")).collect::<Vec<_>>().join("\n");
    tab.update(cx, |t, cx| {
        let mut b = Block::new(1, "shop=#".into(), sql.clone());
        b.statements = vec![sql.clone()];
        b.mark = Mark::Ok;
        b.finished = Some(chrono::Local::now());
        t.blocks.push(b);
        t.next_block = 2;
        t.open_statement(1, cx);
    });
    let frame = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |t, cx| {
                t.statement_rows_built.set(0);
                cx.notify();
            });
            window.render_frame(cx);
            let t = tab.read(cx);
            (t.statement_rows_built.get(), t.scroll.max_offset().y)
        })
        .expect("window is open")
    };
    // Measured once, whole.
    frame(cx);
    let (_, tall) = frame(cx);
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| t.focus_prompt(window, cx));
        window.render_frame(cx);
        window.input("s", cx);
    })
    .expect("window is open");
    let (built, height) = frame(cx);
    assert!(built > 0 && built <= 500, "{built} of 5000 lines built for a key");
    assert!((height - tall).abs() < px(30.), "the lines out of sight keep their room: {height} of {tall}");
}

fn steps_test(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, tab: gpui_kit::Entity<TerminalTab>) {
    let shown = Rc::new(RefCell::new(Vec::new()));
    let seen = shown.clone();
    let _watch = cx.update(|cx| {
        cx.subscribe(&tab, move |_, e: &TerminalEvent, _| {
            if let TerminalEvent::ShowStep(n) = e {
                seen.borrow_mut().push(*n);
            }
        })
    });
    tab.update(cx, |t, cx| {
        t.blocks.push(agent_block(1, Some(6)));
        t.blocks.push(agent_block(2, None));
        t.next_block = 3;
        cx.notify();
    });
    cx.run_until_parked();

    // Phase 18: the margin's step button shows the step (ShowStep); the
    // name link and the chip are gone.
    let link = ElementId::from(("terminal-step", 1usize));
    let none = ElementId::from(("terminal-step", 2usize));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Phase 19: the agent's name is the button, labelled with its step.
        assert_eq!(window.find(link.clone()).label(), Some("Claude Code, Step 6"));
        assert!(window.try_find(("terminal-step-answer", 1usize)).is_none(), "no name link");
        // A block without a step has no step button.
        assert!(window.try_find(none).is_none(), "a block without a step has no step button");
    })
    .expect("the test window is open");

    cx.update_window(window, |_, window, cx| window.click(link, cx)).expect("the test window is open");
    cx.run_until_parked();
    assert_eq!(*shown.borrow(), [6]);

    // 17d: a code run's step says so at the end of its agent line.
    tab.update(cx, |t, cx| {
        let mut b = agent_block(3, Some(263));
        b.agent.as_mut().unwrap().code_run = Some(CodeRunStep::new("c4", 6));
        t.blocks.push(b);
        t.next_block = 4;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // One number pair: the chip says the run's step, not "Step 263".
        // Phase 19: the agent's name is the button; its label adds the step.
        assert_eq!(window.find(("terminal-step", 3usize)).label(), Some("Claude Code, code run c4, step 6"));
        assert_eq!(window.find(("terminal-step", 1usize)).label(), Some("Claude Code, Step 6"), "outside a run, the page's step");
    })
    .expect("the test window is open");

    // 17d: the run's stop cancels its statement with the run's line.
    tab.update(cx, |t, cx| {
        let mut b = agent_block(4, Some(264));
        b.mark = Mark::Running;
        b.agent.as_mut().unwrap().code_run = Some(CodeRunStep::new("c4", 7));
        t.blocks.push(b);
        t.next_block = 5;
        t.collab.code_run_stopped = Some(4);
        t.end_block(4, Mark::Cancelled, cx);
        let b = t.blocks.iter().find(|b| b.id == 4).unwrap();
        assert_eq!(b.lines.last().map(|l| l.text.as_str()), Some(CODE_RUN_STOPPED));
        assert_eq!(t.collab.code_run_stopped, None);
    });

    // 17i: the registered name shows; the program's stays the key.
    tab.update(cx, |t, cx| {
        t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: false }, cx);
        t.set_agent_connected(true, cx);
        assert_eq!(t.agent_display_name().as_deref(), Some("Claude Code"), "before register: the program");
        let who = AgentIdentity { name: "RaviBot".into(), program: "Claude Code".into(), path: "/usr/bin/claude".into(), session: Some("as_7f3a91c2".into()), ..Default::default() };
        t.set_agent_identity(Some(who), cx);
        assert_eq!(t.agent_display_name().as_deref(), Some("RaviBot"));
        assert_eq!(t.agent_name(), Some("Claude Code"), "the key is unchanged");
        // A block made now keeps the name it was made under.
        t.collab.next = Some(crate::tab::collab::NextRun {
            by: RunBy::Agent,
            reason: "r".into(),
            step: Some(300),
            from_history: false,
            guest: None,
            approved: None,
            added: Vec::new(),
            names: Vec::new(),
            ask_name: None,
            always_allowed: None,
            sent_by: None,
            code_run: None,
            session: None,
        });
        let mut b = Block::new(5, "shop=#".into(), "SELECT 5;".into());
        t.stamp_block(&mut b);
        let agent = b.agent.clone().expect("the agent's block");
        assert_eq!((agent.name.as_str(), agent.shown_name()), ("Claude Code", "RaviBot"));
        b.mark = Mark::Ok;
        t.blocks.push(b);
        t.next_block = 6;
        // Rename: refused shows why and keeps the field; done closes it.
        t.set_agent_rename_result(Err("ShopBot is another agent session's name".into()), cx);
        assert_eq!(t.agent_rename_state(), (true, Some("ShopBot is another agent session's name")));
        t.set_agent_rename_result(Ok(()), cx);
        assert_eq!(t.agent_rename_state(), (false, None));
        // One session, one name: a rename relabels its earlier blocks.
        let renamed = t.agent_identity().cloned().map(|i| AgentIdentity { name: "OpsBot".into(), ..i });
        t.set_agent_identity(renamed, cx);
        let b = t.blocks.iter().find(|b| b.id == 5).unwrap();
        assert_eq!(b.agent.as_ref().map(|a| (a.name.as_str(), a.shown_name())), Some(("Claude Code", "OpsBot")));
        let back = t.agent_identity().cloned().map(|i| AgentIdentity { name: "RaviBot".into(), ..i });
        t.set_agent_identity(back, cx);
        cx.notify();
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Its margin mark opens AgentDetails; the step button shows the step.
        let trigger = jnana_ui::AgentDetails::part("terminal-agent-5", "trigger");
        assert_eq!(window.find(trigger).label(), Some("About RaviBot"));
        assert_eq!(window.find(("terminal-step", 5usize)).label(), Some("RaviBot, Step 300"));
        // The strip's mark too.
        assert_eq!(window.find(jnana_ui::AgentDetails::part("terminal-strip-agent", "trigger")).label(), Some("About RaviBot"));
    })
    .expect("the test window is open");

    // A note line of the agent's (a saved-code step) kept in older saved
    // state still draws; nothing creates new ones (a block means SQL sent).
    let before = tab.update(cx, |t, _| t.blocks.len());
    let note = tab.update(cx, |t, cx| {
        let id = t.next_block;
        t.next_block += 1;
        let mut b = Block::new(id, String::new(), String::new());
        b.agent_note = true;
        b.mark = Mark::Ok;
        b.run_by = RunBy::Agent;
        b.agent = Some(BlockAgent { name: "Claude Code".into(), reason: "Saved code 'Table sizes' for reuse".into(), step: None, from_history: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: Some(CodeRunStep::new("c4", 9)), display: Some("RaviBot".into()), autocommit: None });
        t.blocks.push(b);
        cx.notify();
        id
    });
    assert_eq!(tab.update(cx, |t, _| t.blocks.len()), before + 1);
    tab.update(cx, |t, _| {
        let b = t.blocks.iter().find(|b| b.id == note).unwrap();
        assert!(b.agent_note && b.input.is_empty() && b.statements.is_empty(), "a note, nothing sent");
        assert_eq!(b.agent.as_ref().map(|a| (a.shown_name(), a.reason.as_str())), Some(("RaviBot", "Saved code 'Table sizes' for reuse")));
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(jnana_ui::AgentDetails::part(&format!("terminal-agent-{note}"), "trigger")).label(), Some("About RaviBot"));
    })
    .expect("the test window is open");

    // Phase 18 (14), QA: the agent's line types in frame by frame, from
    // the clock; the painted text is the typed prefix of the final text.
    let sql = "select count(*) from orders where status = 'paid' and total > 100;";
    let painted = |window: &Window| {
        let statement = ElementId::from("terminal-agent-statement");
        gpui_kit::base::test_support::texts(window).into_iter().find(|t| t.path().contains(&statement)).map(|t| t.text().to_string())
    };
    cx.update(|cx| cx.set_reduce_motion(false));
    tab.update(cx, |t, cx| {
        t.show_agent_line(sql, None, cx);
        t.describe_agent_line(Some("Paid orders over 100"), Some("You asked how many"), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(painted(window).as_deref(), None | Some("")), "0 ms: the line opens, caret only");
        // The title and reason show at once.
        let texts: Vec<String> = gpui_kit::base::test_support::texts(window).into_iter().map(|t| t.text().to_string()).collect();
        assert!(texts.iter().any(|t| t == "Paid orders over 100") && texts.iter().any(|t| t == "You asked how many"), "title · reason at once: {texts:?}");
    })
    .expect("the test window is open");
    let left = tab.read_with(cx, |t, _| t.agent_line_typing_left());
    // One line: 1 s (2 s is only the ceiling, for 5 lines and more).
    assert!(left >= std::time::Duration::from_secs(1) && left <= std::time::Duration::from_millis(1_100), "the run waits for its 1 s of typing: {left:?}");
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let part = painted(window).expect("the agent's statement is painted");
        assert!(!part.is_empty() && part.len() < sql.len() && sql.starts_with(&part), "500 ms: part of it, unchanged: {part:?}");
        assert_eq!(part.len(), sql.len() / 2, "500 ms: half of it");
    })
    .expect("the test window is open");
    cx.executor().advance_clock(std::time::Duration::from_millis(600));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(painted(window).as_deref(), Some(sql), "past 1 s: all of it");
    })
    .expect("the test window is open");
    assert_eq!(tab.read_with(cx, |t, _| t.agent_line_typing_left()), std::time::Duration::ZERO);
    tab.update(cx, |t, cx| {
        t.collab.line = None;
        cx.notify();
    });
    cx.update(|cx| cx.set_reduce_motion(true));

    // 17c: while a run lives here, the strip's Stop stops the run.
    tab.update(cx, |t, cx| {
        t.set_code_run_step(Some(CodeRunStep::new("c4", 7)));
        cx.notify();
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("agent-stop-run").is_some(), "Stop code run on the strip");
        assert!(window.try_find("terminal-strip-run").is_some(), "the strip's run state (Running code · step 7)");
    })
    .expect("the test window is open");
    tab.update(cx, |t, cx| {
        t.set_code_run_step(None);
        cx.notify();
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("agent-stop-run").is_none(), "no run, no Stop code run");
    })
    .expect("the test window is open");

    // 17d: the run's end withdraws what it handed over, and only that.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.set_code_run_step(Some(CodeRunStep::new("c4", 8)));
            assert_eq!(t.code_run_step(), Some(&CodeRunStep::new("c4", 8)));
            t.collab.ask = Some(Ask { sql: "SELECT 2;".into(), asked: "SELECT 2;".into(), name: String::new(), reason: "r".into(), step: Some(265), code_run: t.code_run_step().cloned(), guest: None });
            t.set_input("SELECT 2;", window, cx);
            // Another run's end leaves it.
            assert!(t.end_code_run("c5", window, cx).is_empty());
            assert!(t.ask().is_some());
            let ended = t.end_code_run("c4", window, cx);
            assert_eq!(ended.ask.as_deref(), Some("SELECT 2;"));
            assert_eq!((ended.cancelled, ended.card.as_ref(), ended.question.as_ref()), (None, None, None));
            assert!(t.ask().is_none(), "withdrawn");
            assert_eq!(t.take_ask_outcome(), Some(AskOutcome::NoAnswer), "withdrawn, not declined: the user never answered it");
            assert_eq!(t.input(cx), "", "the prompt held only what was handed over");
            assert_eq!(t.code_run_step(), None, "the run's tag goes with it");
            let line = t.collab.answers.last().map(|(_, l)| l.text.clone()).unwrap_or_default();
            assert!(line.starts_with(&format!("Not run. {CODE_RUN_ENDED} · ")), "{line}");
        });
    })
    .expect("the test window is open");

    // Live QA D7: a write of the run held by the user's transaction (no
    // card) is withdrawn by the run's end: the Commit bar's line goes
    // and nothing of it is left to evaluate once the user commits.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.set_code_run_step(Some(CodeRunStep::new("c83", 1)));
            t.hold_write("delete from jnana_tt where id = 99;", Some("Delete nothing".into()), cx);
            assert!(t.holds_write() && t.awaits_approval());
            // Another run's end leaves it.
            assert!(t.end_code_run("c84", window, cx).is_empty());
            assert!(t.holds_write());
            let ended = t.end_code_run("c83", window, cx);
            assert_eq!(ended.card.as_deref(), Some("delete from jnana_tt where id = 99;"));
            assert!(!t.holds_write() && !t.awaits_approval(), "withdrawn: no Commit bar line, nothing waits");
            assert!(t.held_write_title(cx).is_none());
            let line = t.collab.answers.last().map(|(_, l)| l.text.clone()).unwrap_or_default();
            // QA Run 3, D7: it sits under the user's block, so it names
            // whose write didn't run, never reading as the user's.
            assert!(line.contains("’s “Delete nothing” not run: its code run ended · ") || line.contains("'s “Delete nothing” not run: its code run ended · "), "{line}");
            assert!(!line.starts_with("Not run"), "{line}");
        });
    })
    .expect("the test window is open");
}

// -----------------------------------------------------------------------
// Agent truth repro (18 Dec, the user's VisaFeeBot run c2 on PODIMPL
// NFS): an agent comes back to a terminal whose connection isn't
// connected and runs a statement; the run sat 87.6 s with nothing said
// until it was cancelled ("Not run: … hadn't opened yet." Cancelled.).
// These record what the terminal does; they fail until the fix.
// -----------------------------------------------------------------------

/// The terminal's link, in words.
fn link_word(t: &TerminalTab) -> &'static str {
    match &t.link {
        super::super::Link::Closed => "Closed",
        super::super::Link::Waiting => "Waiting",
        super::super::Link::Opening(_) => "Opening",
        super::super::Link::Open { .. } => "Open",
        super::super::Link::Failed(_) => "Failed",
    }
}

/// What the terminal shows and does now, in one line.
fn seen_now(t: &TerminalTab, cx: &gpui_kit::App) -> String {
    let (_, header, _) = t.header_state(cx);
    let block = t.blocks.last().map(|b| format!("block #{} {:?} {:?}", b.id, b.mark, b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>())).unwrap_or_else(|| "no block".into());
    let age = t.connect_since.map(|s| format!("{} ms", s.elapsed().as_millis())).unwrap_or_else(|| "none".into());
    format!(
        "link {}, running {}, header {header:?}, prompt {:?}, connect clock {age}, registry {:?}, {block}",
        link_word(t),
        t.is_running(),
        t.prompt_mode(cx),
        ConnectionRegistry::global(cx).read(cx).status(t.connection),
    )
}

/// A terminal whose connection is connecting and never answers (a
/// reconnect or connect in flight: the VPN down, the keychain prompt
/// unanswered, a server that doesn't answer). The agent that comes
/// back is set on it.
fn on_a_connect_that_never_answers(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<TerminalTab>) {
    let (window, tab) = open_tab(cx);
    let conn = tab.read_with(cx, |t, _| t.connection);
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
    tab.update(cx, |t, cx| t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: true, ask_writes: false }, cx));
    cx.run_until_parked();
    (window, tab)
}

/// Past the terminal's connect deadline (CONNECT_TIMEOUT, on the real
/// clock): the clock it started is moved back, then the watch looks.
fn past_the_connect_deadline(cx: &mut TestAppContext, tab: &gpui_kit::Entity<TerminalTab>) {
    tab.update(cx, |t, _| {
        if t.connect_since.is_some() {
            t.connect_since = Some(std::time::Instant::now() - super::super::CONNECT_TIMEOUT - std::time::Duration::from_secs(1));
        }
    });
    for _ in 0..4 {
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
    }
}

/// Control: with no run waiting, the terminal's open gives up at its
/// deadline and says why (it does).
#[gpui_kit::test]
fn an_open_with_no_run_waiting_gives_up_at_its_deadline(cx: &mut TestAppContext) {
    let (_window, tab) = on_a_connect_that_never_answers(cx);
    tab.update(cx, |t, cx| t.open_now(cx));
    cx.run_until_parked();
    let before = tab.read_with(cx, |t, cx| seen_now(t, cx));
    past_the_connect_deadline(cx, &tab);
    let after = tab.read_with(cx, |t, cx| seen_now(t, cx));
    assert!(tab.read_with(cx, |t, _| link_word(t) == "Failed"), "gives up: before {before} | after {after}");
}

/// Repro: an agent's run (run, codemode's jnana.run, ask_to_run's Run,
/// run_file's statements all start here) on a terminal whose
/// connection is connecting waits with no end: every 50 ms poll of the
/// run calls ensure_open, which restarts the connect clock, so the
/// 25 s deadline never comes. The block spins, the header says "Not
/// connected", and the agent hears nothing until it is cancelled.
#[gpui_kit::test]
fn an_agent_s_run_on_a_connect_that_never_answers_ends_by_the_deadline(cx: &mut TestAppContext) {
    let (window, tab) = on_a_connect_that_never_answers(cx);
    let started = cx
        .update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(2), None, window, cx)))
        .expect("the test window is open");
    assert!(started, "the run starts");
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    let waiting = tab.read_with(cx, |t, cx| seen_now(t, cx));
    past_the_connect_deadline(cx, &tab);
    let after = tab.read_with(cx, |t, cx| seen_now(t, cx));
    // A minute more of polls (the app's clock).
    for _ in 0..60 {
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
    }
    let later = tab.read_with(cx, |t, cx| seen_now(t, cx));
    let ended = tab.read_with(cx, |t, _| !t.is_running());
    assert!(ended, "the run ends with Not run by the deadline.\n  waiting: {waiting}\n  past the deadline: {after}\n  a minute on: {later}");
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        let b = t.blocks.last().expect("its block");
        assert_eq!(b.mark, Mark::Refused, "not run, never an error: {seen}");
        assert!(b.lines.iter().any(|l| l.text.starts_with("Not run · not connected: couldn’t connect to the server within 25 s") && l.text.ends_with("Nothing was sent.")), "{seen}");
        // The prompt stays usable: Try again opens again.
        assert!(matches!(t.prompt_mode(cx), super::super::offline::PromptMode::Down(_)), "{seen}");
        assert!(matches!(t.link_state(), super::super::LinkState::Failed(_)), "{seen}");
    });
}

/// Repro: the same for the user's own statement typed at the prompt
/// (the prompt stays live while the terminal waits).
#[gpui_kit::test]
fn a_typed_statement_on_a_connect_that_never_answers_ends_by_the_deadline(cx: &mut TestAppContext) {
    let (window, tab) = on_a_connect_that_never_answers(cx);
    let mode = tab.read_with(cx, |t, cx| format!("{:?}", t.prompt_mode(cx)));
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit("select 1;", window, cx))).expect("the test window is open");
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    let waiting = tab.read_with(cx, |t, cx| seen_now(t, cx));
    past_the_connect_deadline(cx, &tab);
    let after = tab.read_with(cx, |t, cx| seen_now(t, cx));
    let ended = tab.read_with(cx, |t, _| !t.is_running());
    assert!(ended, "the run ends with Not run by the deadline.\n  prompt before ↵: {mode}\n  waiting: {waiting}\n  past the deadline: {after}");
}

/// A TCP proxy on a local port to `to` (as app/tests/reconnect.rs);
/// `kill` shuts the port and every socket through it: the sessions
/// through it are dead, though nothing told them.
struct Proxy {
    port: u16,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    open: std::sync::Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
}

impl Proxy {
    fn start(to: &'static str) -> Proxy {
        use std::net::{Shutdown, TcpListener, TcpStream};
        use std::sync::atomic::Ordering;
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        listener.set_nonblocking(true).expect("non-blocking");
        let port = listener.local_addr().expect("its address").port();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let open: std::sync::Arc<std::sync::Mutex<Vec<TcpStream>>> = Default::default();
        let (s, o) = (stop.clone(), open.clone());
        std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((client, _)) => {
                        let Ok(server) = TcpStream::connect(to) else { continue };
                        _ = client.set_nonblocking(false);
                        for (mut from, mut into) in [(client.try_clone().expect("clone"), server.try_clone().expect("clone")), (server.try_clone().expect("clone"), client.try_clone().expect("clone"))] {
                            std::thread::spawn(move || {
                                _ = std::io::copy(&mut from, &mut into);
                                _ = into.shutdown(Shutdown::Both);
                            });
                        }
                        o.lock().expect("lock").extend([client, server]);
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
        });
        Proxy { port, stop, open }
    }

    fn kill(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        for s in self.open.lock().expect("lock").drain(..) {
            _ = s.shutdown(std::net::Shutdown::Both);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Runs the app and the real sockets until `done`; whether it came
/// within `secs`.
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

/// Agent truth: a session found lost is not "Connected". The local
/// Postgres through a proxy; the terminal opens, the proxy dies (the
/// network dropped), a statement finds the session lost. The header
/// says Session lost, link_state is Lost, the prompt isn't live, and
/// an agent's run is refused at once (nothing sent, nothing waits).
/// Needs the local test Postgres (postgres/jnana@localhost:5432/shop);
/// skipped without it.
#[gpui_kit::test]
fn a_lost_session_is_not_connected(cx: &mut TestAppContext) {
    const SERVER: &str = "127.0.0.1:5432";
    if std::net::TcpStream::connect_timeout(&SERVER.parse().expect("an address"), std::time::Duration::from_millis(300)).is_err() {
        eprintln!("skipped: no local Postgres at {SERVER}");
        return;
    }
    let (window, _first) = open_tab(cx);
    let proxy = Proxy::start(SERVER);
    let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
    p.name = "Shop Lost".into();
    p.host = "127.0.0.1".into();
    p.port = proxy.port;
    p.database = "shop".into();
    p.user = "postgres".into();
    p.password = "jnana".into();
    let id = p.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    // A terminal of its own on that connection, opened now.
    let tab = cx
        .update_window(window, |_, window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), id, true, window, cx)))
        .expect("the test window is open");
    tab.update(cx, |t, cx| t.open_now(cx));
    let opened = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| t.link_state() == super::super::LinkState::Open));
    assert!(opened, "opens through the proxy: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
    assert_eq!(tab.read_with(cx, |t, cx| t.header_state(cx).1), "Connected");
    assert_eq!(tab.read_with(cx, |t, _| t.lost_since()), None, "open: never lost");

    proxy.kill();
    // A statement finds the session gone.
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit("select 1;", window, cx))).expect("the test window is open");
    // (session_lost: a look that stamps nothing; this tab is never drawn,
    // as one behind another tab.)
    let lost = pump_until(cx, 60, |cx| tab.read_with(cx, |t, _| !t.is_running() && t.session_lost()));
    assert!(lost, "found lost: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
    // CS6: the time of the loss, stamped by its event while hidden, not
    // when it is first read (the status bar would say "just now").
    std::thread::sleep(std::time::Duration::from_millis(500));
    let since = tab.read_with(cx, |t, _| t.lost_since()).expect("lost since");
    assert!(since.elapsed() >= std::time::Duration::from_millis(450), "stamped at the loss: {} ms ago", since.elapsed().as_millis());
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert_eq!(t.header_state(cx).1, "Session lost", "{seen}");
        assert_eq!(t.conn_state(cx), jnana_ui::status::ConnState::Lost, "{seen}");
        assert_eq!(t.conn_state(cx).actions(), &[jnana_ui::status::ConnAction::Reconnect], "{seen}");
        assert_eq!(t.prompt_mode(cx), super::super::offline::PromptMode::Down(super::super::Offline::SessionLost), "{seen}");
        assert!(t.session().is_some(), "kept (its pid, what it held): {seen}");
    });
    // CS6: when it was first seen lost, the same on every read.
    let first = tab.read_with(cx, |t, _| t.lost_since());
    assert!(first.is_some(), "lost since a moment");
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(tab.read_with(cx, |t, _| t.lost_since()), first, "kept, not reset on each read");
    // An agent comes back and runs: refused at once, not waiting.
    tab.update(cx, |t, cx| t.set_agent(jnana_db::AgentSession { name: "Claude Code".into(), read_only: true, ask_writes: false }, cx));
    let before = tab.read_with(cx, |t, _| t.blocks.len());
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 2;", "check it", Some(3), None, window, cx))).expect("the test window is open");
    let ended = pump_until(cx, 3, |cx| tab.read_with(cx, |t, _| !t.is_running() && t.blocks.len() > before));
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(ended, "ends at once: {seen}");
        let b = t.blocks.last().expect("its block");
        assert_eq!(b.mark, Mark::Refused, "{seen}");
        assert!(b.lines.iter().any(|l| l.text.starts_with("Not run · not connected") && l.text.contains("session was lost")), "{seen}");
    });
    // Reconnect drops the lost session: no longer "lost since".
    tab.update(cx, |t, cx| t.try_again(cx));
    assert_eq!(tab.read_with(cx, |t, _| t.lost_since()), None, "cleared on reopen");
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.disconnect(id, cx)));
    pump_until(cx, 2, |_| false);
}

/// A terminal of its own on the local test Postgres, reached on `port`, or
/// `None` without that server.
fn live_postgres_tab(cx: &mut TestAppContext, port: Option<u16>, confirm_commits: bool) -> Option<(gpui_kit::AnyWindowHandle, gpui_kit::Entity<TerminalTab>)> {
    const SERVER: &str = "127.0.0.1:5432";
    if std::net::TcpStream::connect_timeout(&SERVER.parse().expect("an address"), std::time::Duration::from_millis(300)).is_err() {
        eprintln!("skipped: no local Postgres at {SERVER}");
        return None;
    }
    let (window, _first) = open_tab(cx);
    let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
    p.name = "Shop Told".into();
    p.host = "127.0.0.1".into();
    p.port = port.unwrap_or(5432);
    p.database = "shop".into();
    p.user = "postgres".into();
    p.password = "jnana".into();
    p.confirm_commits = confirm_commits;
    let id = p.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let tab = cx
        .update_window(window, |_, window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), id, true, window, cx)))
        .expect("the test window is open");
    tab.update(cx, |t, cx| t.open_now(cx));
    let opened = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| t.link_state() == super::super::LinkState::Open));
    assert!(opened, "opens: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
    Some((window, tab))
}

/// Types `sql` and waits until it has been answered.
fn answered(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, tab: &gpui_kit::Entity<TerminalTab>, sql: &str) {
    let before = tab.read_with(cx, |t, _| t.blocks.len());
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit(sql, window, cx))).expect("the test window is open");
    let done = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| !t.is_running() && t.blocks.len() > before));
    assert!(done, "{sql} answered: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
}

/// A misspelled verb runs inside Jnana's read-only guard, which ends
/// with it: no transaction stays behind, and the next one is not "aborted".
/// Needs the local test Postgres; skipped without it.
#[gpui_kit::test]
fn a_mistyped_statement_leaves_no_transaction_behind(cx: &mut TestAppContext) {
    let Some((window, tab)) = live_postgres_tab(cx, None, true) else { return };
    answered(cx, window, &tab, "SELEC 1;");
    answered(cx, window, &tab, "SELECT 1;");
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.txn_shown(cx), crate::prompt::TxnShown::Idle, "{}", seen_now(t, cx));
        assert!(t.blocks.iter().all(|b| !b.writes(jnana_db::Engine::Postgres)), "a misspelled verb is no write: {}", seen_now(t, cx));
    });
    answered(cx, window, &tab, "BEGIN;");
    answered(cx, window, &tab, "CREATE TEMP TABLE jnana_told (x int);");
    tab.read_with(cx, |t, cx| assert!(matches!(t.txn_shown(cx), crate::prompt::TxnShown::Open { .. }), "{}", seen_now(t, cx)));
    // The ROLLBACK joins the transaction's own block, so no block is added:
    // the answer is the transaction gone.
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit("ROLLBACK;", window, cx))).expect("the test window is open");
    let done = pump_until(cx, 30, |cx| tab.read_with(cx, |t, cx| !t.is_running() && t.txn_shown(cx) == crate::prompt::TxnShown::Idle));
    assert!(done, "ROLLBACK answered: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
}

/// A session lost with a write open sent no ROLLBACK: none is shown, and
/// Jnana's own words say what became of the transaction. Needs the local
/// test Postgres; skipped without it.
#[gpui_kit::test]
fn a_lost_transaction_shows_no_statement_nobody_sent(cx: &mut TestAppContext) {
    let proxy = Proxy::start("127.0.0.1:5432");
    let Some((window, tab)) = live_postgres_tab(cx, Some(proxy.port), false) else { return };
    answered(cx, window, &tab, "CREATE TEMP TABLE jnana_told (x int);");
    answered(cx, window, &tab, "BEGIN;");
    answered(cx, window, &tab, "INSERT INTO jnana_told VALUES (1);");
    proxy.kill();
    answered(cx, window, &tab, "SELECT 1;");
    let told = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| t.memory.rolled_back.is_some()));
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(told, "said: {seen}");
        assert!(!t.blocks.iter().any(|b| b.input.contains("ROLLBACK")), "{seen}");
        let note = &t.memory.rolled_back.as_ref().expect("the note").text;
        assert!(note.contains("; the server undoes the transaction"), "{note}");
    });
}

/// QA Run 11b (c180): the user typed `lksdf;` in the agent's terminal
/// while the agent's call waited; its answer's blocks[0] was the
/// user's block. A call's blocks are its own, found by id and step.
#[gpui_kit::test]
fn a_call_s_blocks_never_include_one_the_user_typed_meanwhile(cx: &mut TestAppContext) {
    let (_window, tab) = open_tab(cx);
    tab.update(cx, |t, _| {
        t.blocks.push(agent_block(1, Some(4)));
        // The call starts: the last block before it.
        let since = 1;
        // The user types meanwhile (its error first, as in the log).
        let mut typed = Block::new(2, "MariaDB [shop]>".into(), "lksdf;".into());
        typed.mark = Mark::Error;
        typed.run_by = RunBy::You;
        t.blocks.push(typed);
        // Then the agent's own statement runs.
        let mut own = agent_block(3, Some(5));
        own.mark = Mark::Error;
        t.blocks.push(own);
        t.next_block = 4;
        let ids = |step| t.call_blocks_since(since, step).iter().map(|b| b.id).collect::<Vec<_>>();
        assert_eq!(ids(Some(5)), vec![3], "only its own block");
        assert_eq!(ids(None), vec![3], "never the user's, even without a step");
    });
}

/// `COMMIT; VACUUM`: the COMMIT joins the write's block of an earlier call,
/// and this call's answer still has it.
#[gpui_kit::test]
fn a_call_s_commit_folded_into_an_earlier_write_is_among_its_blocks(cx: &mut TestAppContext) {
    let (_window, tab) = open_tab(cx);
    tab.update(cx, |t, _| {
        let mut write = agent_block(1, Some(4));
        // Block 2 was this call's COMMIT.
        write.folded.push(2);
        t.blocks.push(write);
        t.blocks.push(agent_block(3, Some(5)));
        t.next_block = 4;
        let ids = |since| t.call_blocks_since(since, Some(5)).iter().map(|b| b.id).collect::<Vec<_>>();
        assert_eq!(ids(1), vec![1, 3], "the folded COMMIT's block and the VACUUM's");
        assert_eq!(ids(2), vec![3], "a later call doesn't get it again");
    });
}

/// QA Run 11b: a name an agent gave a statement (in History, renamed
/// elsewhere) goes only on the agent's blocks of it, never on the
/// same statement the user typed.
#[gpui_kit::test]
fn an_agent_s_name_never_lands_on_a_block_the_user_typed(cx: &mut TestAppContext) {
    let (_window, tab) = open_tab(cx);
    tab.update(cx, |t, cx| {
        let mut own = agent_block(1, Some(2));
        own.input = "lksdf;".into();
        own.statements = vec!["lksdf".into()];
        t.blocks.push(own);
        let mut typed = Block::new(2, "MariaDB [shop]>".into(), "lksdf;".into());
        typed.statements = vec!["lksdf".into()];
        typed.run_by = RunBy::You;
        t.blocks.push(typed);
        t.next_block = 3;
        t.apply_rename("lksdf", "R11b e1", crate::block::NameBy::Agent("Qa31Bot".into()), cx);
        assert_eq!(t.blocks[0].name().map(str::to_string).as_deref(), Some("R11b e1"), "the agent's block");
        assert_eq!(t.blocks[1].name(), None, "the user's typed block keeps no agent name");
        // A name the user gives goes on both.
        t.apply_rename("lksdf", "My typo", crate::block::NameBy::User, cx);
        assert_eq!(t.blocks[1].name().map(str::to_string).as_deref(), Some("My typo"));
    });
}

/// Board CS: the header and the prompt margin say the shared state, in
/// the shared words, with its actions: Not connected, Connecting…, a
/// failed open with Retry, Reconnecting… after Retry, Waiting for
/// Connect while held.
#[gpui_kit::test]
fn the_header_and_margin_say_the_shared_state(cx: &mut TestAppContext) {
    use jnana_ui::status::{ConnAction, ConnState};
    let (window, tab) = on_a_connect_that_never_answers(cx);
    let drawn = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
            window.try_find(ElementId::from(id)).is_some()
        })
        .expect("the test window is open")
    };
    let words = |cx: &mut TestAppContext| tab.read_with(cx, |t, cx| (t.conn_state(cx), t.header_state(cx).1));
    // Not opened yet: Not connected.
    assert_eq!(words(cx), (ConnState::Idle, "Not connected"));
    // Opening: Connecting…
    tab.update(cx, |t, cx| t.open_now(cx));
    cx.run_until_parked();
    assert_eq!(words(cx), (ConnState::Connecting, "Connecting…"));
    // Past the deadline: the failure, with Retry in the margin.
    past_the_connect_deadline(cx, &tab);
    let (state, word) = words(cx);
    assert!(matches!(state, ConnState::Failed(_)), "{state:?}");
    assert_eq!(word, state.words());
    assert_eq!(state.actions(), &[ConnAction::Retry]);
    assert!(drawn(cx, "terminal-retry"), "Retry in the margin");
    assert!(!drawn(cx, "terminal-reconnect"), "Reconnect is for a lost session");
    // Retry: Reconnecting…, the shared spinner.
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_conn_action(ConnAction::Retry, window, cx))).expect("the test window is open");
    cx.run_until_parked();
    assert_eq!(words(cx), (ConnState::Reconnecting, "Reconnecting…"));
    // Held (Production restored): Idle's mark, its own words.
    tab.update(cx, |t, _| t.held = true);
    assert_eq!(words(cx), (ConnState::Idle, "Waiting for Connect"));
}

/// QA Run 12 (1, 2): ↵ never silently becomes a newline while the
/// terminal can't run; a new attempt clears the old failure; ↵ during
/// Retry runs and waits (board ER8).
#[gpui_kit::test]
fn enter_while_not_connected_always_says_or_waits(cx: &mut TestAppContext) {
    let (window, tab) = on_a_connect_that_never_answers(cx);
    tab.update(cx, |t, cx| t.open_now(cx));
    cx.run_until_parked();
    past_the_connect_deadline(cx, &tab);
    // Down: `select 1` (no terminator) + ↵ says why; no newline.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.set_input("select 1", window, cx);
            t.enter(window, cx);
            assert_eq!(t.input(cx), "select 1", "no newline swallowed the ↵");
            let note = t.offline_note().unwrap_or_default().to_string();
            assert!(note.starts_with("Not run: not connected"), "{note}");
        })
    })
    .expect("the test window is open");
    // The failure shows until a new attempt starts, then goes.
    assert!(tab.read_with(cx, |t, cx| !t.failure_lines(cx).is_empty()), "the failure shows");
    tab.update(cx, |t, cx| t.try_again(cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, cx| t.failure_lines(cx).is_empty()), "a new attempt clears it");
    // During Retry, ↵ runs: its block waits for the connection.
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.set_input("select 1;", window, cx);
            t.enter(window, cx);
        })
    })
    .expect("the test window is open");
    assert!(tab.read_with(cx, |t, _| t.is_running()), "runs and waits, shown as running");
    // ER13: at the deadline its block ends Not run, saying why and that
    // nothing was sent (QA Run 12 continued: `;` alone has nothing to
    // send, so it ends at once; a statement waits for this).
    past_the_connect_deadline(cx, &tab);
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(!t.is_running(), "{seen}");
        let b = t.blocks.last().expect("its block");
        assert_eq!(b.mark, Mark::Refused, "{seen}");
        assert!(
            b.lines.iter().any(|l| l.text.starts_with("Not run · not connected: couldn’t connect to the server") && l.text.ends_with("Nothing was sent.")),
            "{seen}"
        );
    });
}

/// Phase 23: a transaction whose COMMIT was on the wire when its session
/// ended arrives as `TxnEnded(Unknown)`. The terminal forgets it (its
/// record of the open transaction is cleared) and marks its blocks with
/// no ending: never Committed, never Rolled back (showing "outcome
/// unknown" is a later phase, docs/PHASE23.md). Through the registry
/// event itself, on a real session: needs the local test Postgres
/// (postgres/jnana@localhost:5432/shop); skipped without it. Writes only
/// to a temp table, in a transaction never committed.
#[gpui_kit::test]
fn an_unknown_commit_outcome_marks_no_ending(cx: &mut TestAppContext) {
    const SERVER: &str = "127.0.0.1:5432";
    if std::net::TcpStream::connect_timeout(&SERVER.parse().expect("an address"), std::time::Duration::from_millis(300)).is_err() {
        eprintln!("skipped: no local Postgres at {SERVER}");
        return;
    }
    let (window, _first) = open_tab(cx);
    let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
    p.name = "Shop Unknown".into();
    p.host = "127.0.0.1".into();
    p.port = 5432;
    p.database = "shop".into();
    p.user = "postgres".into();
    p.password = "jnana".into();
    let id = p.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let tab = cx
        .update_window(window, |_, window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), id, true, window, cx)))
        .expect("the test window is open");
    tab.update(cx, |t, cx| t.open_now(cx));
    let opened = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| t.link_state() == super::super::LinkState::Open));
    assert!(opened, "opens: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
    for sql in ["create temp table jnana_p23_unknown (x int);", "begin;", "insert into jnana_p23_unknown values (1);"] {
        cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit(sql, window, cx))).expect("the test window is open");
        let done = pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| !t.is_running()));
        assert!(done, "{sql}: {}", tab.read_with(cx, |t, cx| seen_now(t, cx)));
    }
    let (key, txn) = tab.read_with(cx, |t, cx| {
        let key = t.session_key().expect("its session");
        let txn = ConnectionRegistry::global(cx).read(cx).txn(key).map(|i| i.id).expect("the transaction is open");
        (key, txn)
    });
    assert!(tab.read_with(cx, |t, _| t.txn_block.is_some()), "the terminal holds the open transaction");
    let ending = jnana_connections::TxnEnding::Unknown { txn, statements: 1, rows_changed: 1, inside: false, prepared: false };
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |_, cx| cx.emit(jnana_connections::RegistryEvent::TxnEnded(key, ending))));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(t.txn_block.is_none(), "its record of the open transaction is cleared: {seen}");
        assert!(t.blocks.iter().all(|b| b.txn_end.is_none()), "no block gets an ending (neither committed nor rolled back): {seen}");
        assert!(t.rolled_back_note().is_none(), "no automatic-rollback note: {seen}");
    });
    // Leave nothing open on the server.
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.submit("rollback;", window, cx))).expect("the test window is open");
    pump_until(cx, 30, |cx| tab.read_with(cx, |t, _| !t.is_running()));
}

/// ER12 (QA Run 12 continued, defect 11): while its first open is in
/// flight (an agent's open_terminal) the margin says Connecting… and
/// the prompt "Opening …", never a live-looking prompt; a new attempt
/// after a failure says Reconnecting….
#[gpui_kit::test]
fn an_open_in_flight_never_looks_live(cx: &mut TestAppContext) {
    let (_window, tab) = on_a_connect_that_never_answers(cx);
    tab.update(cx, |t, cx| t.open_now(cx));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(t.is_opening(), "{seen}");
        assert_eq!(t.prompt_mode(cx), super::super::offline::PromptMode::Retrying, "{seen}");
        assert_eq!(t.conn_state(cx), jnana_ui::status::ConnState::Connecting, "{seen}");
    });
    past_the_connect_deadline(cx, &tab);
    tab.update(cx, |t, cx| t.open_now(cx));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert_eq!(t.conn_state(cx), jnana_ui::status::ConnState::Reconnecting, "{seen}");
    });
}

/// QA Run 12 continued, item 5: ↵ while a statement runs here keeps the
/// text and says why, under the prompt; the next ↵ after it ends runs.
#[gpui_kit::test]
fn enter_while_a_statement_runs_says_why(cx: &mut TestAppContext) {
    let (window, tab) = on_a_connect_that_never_answers(cx);
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(1), None, window, cx))).expect("the test window is open");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.is_running()), "the agent's statement waits, running");
    let before = tab.read_with(cx, |t, _| t.blocks.len());
    cx.update_window(window, |_, window, cx| {
        tab.update(cx, |t, cx| {
            t.set_input("select 99;", window, cx);
            t.enter(window, cx);
            assert_eq!(t.input(cx), "select 99;", "kept in the prompt");
            let note = t.busy_note.clone().unwrap_or_default();
            assert!(note.starts_with("Not run: ") && note.contains("is running a statement here"), "{note}");
        })
    })
    .expect("the test window is open");
    assert_eq!(tab.read_with(cx, |t, _| t.blocks.len()), before, "no block for the held ↵");
}

/// QA Run 12 (3): one deadline. While the connection itself connects,
/// its connect decides; the terminal ends with it, not at its own 25 s.
#[gpui_kit::test]
fn the_connection_s_own_connect_decides_while_it_connects(cx: &mut TestAppContext) {
    let (window, tab) = on_a_connect_that_never_answers(cx);
    let conn = tab.read_with(cx, |t, _| t.connection);
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(2), None, window, cx))).expect("the test window is open");
    cx.run_until_parked();
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
    cx.run_until_parked();
    past_the_connect_deadline(cx, &tab);
    let still = tab.read_with(cx, |t, cx| seen_now(t, cx));
    assert!(tab.read_with(cx, |t, _| t.is_running()), "the connection is still connecting: no terminal deadline of its own: {still}");
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(conn, "connection timed out", std::time::SystemTime::now(), cx)));
    for _ in 0..3 {
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
    }
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(!t.is_running(), "ends with the connection's connect: {seen}");
        let b = t.blocks.last().expect("its block");
        assert_eq!(b.mark, Mark::Refused, "{seen}");
        assert!(b.lines.iter().any(|l| l.text == "Not run · not connected: couldn’t connect to the server: connection timed out. Nothing was sent."), "{seen}");
    });
}

/// QA Run 12 (4): Esc while the connection opens (an agent's
/// open_terminal waiting on it) stops it at once: the open fails with
/// why, which is what the agent's wait reads.
#[gpui_kit::test]
fn esc_stops_an_open_at_once(cx: &mut TestAppContext) {
    let (window, tab) = on_a_connect_that_never_answers(cx);
    let conn = tab.read_with(cx, |t, _| t.connection);
    tab.update(cx, |t, cx| t.open_now(cx));
    cx.run_until_parked();
    // The connect it waits on was started elsewhere (an agent's
    // open_terminal starts it from the app).
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.is_opening()));
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.on_interrupt(&crate::Interrupt, window, cx))).expect("the test window is open");
    cx.run_until_parked();
    // CS4 (defect 4): the connection stops connecting at the same moment.
    assert_ne!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(conn)), jnana_connections::ConnStatus::Connecting, "the switcher and status bar no longer say Connecting");
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(!t.is_opening(), "stopped: {seen}");
        assert_eq!(t.open_error(), Some(super::super::offline::stopped_text("the server").as_str()), "{seen}");
        // A user's Esc is no error: Not connected (muted), with Retry.
        let state = t.conn_state(cx);
        assert_eq!(state, jnana_ui::status::ConnState::Idle, "{seen}");
        assert_eq!(t.header_state(cx).1, "Not connected", "{seen}");
        assert_eq!(t.conn_actions(&state), &[jnana_ui::status::ConnAction::Retry], "{seen}");
    });
    // CS4 (defect 5): a new connect of its connection (a focus, ⌃⌘N,
    // the switcher) is this terminal's attempt too: Connecting together.
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(conn, cx)));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(t.is_opening(), "follows the connection's new attempt: {seen}");
        assert!(t.failure_lines(cx).is_empty(), "the stop line goes with the new attempt: {seen}");
    });
}

/// QA Run 12 (5): a new agent terminal knows its agent and name before
/// its open starts (`new` opened first, as the user's, and the agent's
/// first run reopened it: Activity's "jnana" connect rows).
#[gpui_kit::test]
fn an_agent_terminal_opens_as_its_agent_from_the_start(cx: &mut TestAppContext) {
    let (window, first) = open_tab(cx);
    let conn = first.read_with(cx, |t, _| t.connection);
    let agent = jnana_db::AgentSession { name: "Claude Code".into(), read_only: true, ask_writes: false };
    let identity = crate::tab::AgentIdentity { name: "Qa32Bot".into(), ..Default::default() };
    let tab = cx
        .update_window(window, |_, window, cx| cx.new(|cx| TerminalTab::new_for_agent(Uuid::new_v4(), conn, agent, Some(identity), window, cx)))
        .expect("the test window is open");
    tab.read_with(cx, |t, _| {
        assert_eq!(t.agent.as_ref().map(|a| a.name.to_string()).as_deref(), Some("Claude Code"));
        assert_eq!(t.identity.agent.as_ref().map(|i| i.name.to_string()).as_deref(), Some("Qa32Bot"));
        assert_ne!(link_word(t), "Closed", "its open started, after both were set");
    });
}

/// Esc frees a waiting run at once, with the lines the user's block 1
/// has (it does): nothing was sent, and it says so.
#[gpui_kit::test]
fn esc_frees_a_run_waiting_for_its_connection(cx: &mut TestAppContext) {
    let (window, tab) = on_a_connect_that_never_answers(cx);
    cx.update_window(window, |_, window, cx| tab.update(cx, |t, cx| t.run_as_agent("select 1;", "check it", Some(2), None, window, cx))).expect("the test window is open");
    cx.executor().advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    tab.update(cx, |t, cx| t.cancel(cx));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        let seen = seen_now(t, cx);
        assert!(!t.is_running(), "{seen}");
        let b = t.blocks.last().expect("its block");
        assert_eq!(b.mark, Mark::Cancelled, "{seen}");
        let texts: Vec<&str> = b.lines.iter().map(|l| l.text.as_str()).collect();
        assert!(texts.contains(&"Not run: the terminal’s connection to the server hadn’t opened yet."), "{seen}");
    });
}
