//! Headless tests of the terminal tab's pure helpers (follow-the-foot,
//! who a transaction's writers are, the gate's and connect's wording, the
//! run's mark folding).
//!
//! Not here: tests of a part's own module (each `tab/*.rs` keeps its own) and
//! the drawing tests (`view.rs`).

use super::*;

/// Phase 18 (13): output follows only a view at its foot.
#[test]
fn the_transcript_follows_only_from_its_foot() {
    let line = gpui_kit::px(21.);
    assert!(follows(gpui_kit::px(0.), gpui_kit::px(0.), line), "shorter than the view: a new terminal");
    assert!(follows(gpui_kit::px(-400.), gpui_kit::px(400.), line), "at the foot");
    assert!(follows(gpui_kit::px(-380.), gpui_kit::px(400.), line), "within one line of it");
    assert!(!follows(gpui_kit::px(-300.), gpui_kit::px(400.), line), "scrolled up to read: stays put");
    assert!(!follows(gpui_kit::px(0.), gpui_kit::px(400.), line), "at the top of a long transcript");
    // D1, D2: kept at the foot frame to frame (2 px), from where the
    // last frame ended, whatever grew since.
    let pin = gpui_kit::px(2.);
    assert!(follows(gpui_kit::px(-400.), gpui_kit::px(400.), pin), "ended the last frame at the foot");
    assert!(!follows(gpui_kit::px(-390.), gpui_kit::px(400.), pin), "a small scroll up is the user's");
}

#[test]
fn whose_writes_a_transaction_holds_comes_from_its_blocks() {
    let pg = Engine::Postgres;
    let block = |id: u64, sql: &str, by: block::RunBy, dry: bool| {
        let mut b = crate::Block::new(id, "shop=>".into(), sql.into());
        b.statements = vec![sql.into()];
        b.run_by = by;
        if by == block::RunBy::Agent {
            b.agent = Some(block::BlockAgent {
                name: "Claude Code".into(),
                reason: "r".into(),
                step: None,
                from_history: false,
                dry_run: dry,
                approved: None,
                added: Vec::new(),
                always_allowed: None,
                sent_by: None,
                code_run: None,
                display: None,
                autocommit: None,
            });
        }
        b
    };
    let agent = block(1, "UPDATE t SET a = 1 WHERE id = 1", block::RunBy::Agent, false);
    let dry = block(2, "UPDATE t SET a = 2 WHERE id = 1", block::RunBy::Agent, true);
    let read = block(3, "SELECT 1", block::RunBy::You, false);
    let mine = block(4, "DELETE FROM t WHERE id = 9", block::RunBy::You, false);
    assert_eq!(writers([&agent, &read].into_iter(), pg), (Some("Claude Code".into()), false));
    assert_eq!(writers([&dry, &mine].into_iter(), pg), (None, true), "a dry run never counts");
    assert_eq!(writers([&agent, &mine].into_iter(), pg), (Some("Claude Code".into()), true));
    // The user's decision (13 Dec, C8): a transaction the agent began
    // with its own BEGIN is the agent's to end, unless you wrote in it.
    let begin = block(5, "begin", block::RunBy::Agent, false);
    let your_begin = block(6, "BEGIN", block::RunBy::You, false);
    assert_eq!(agent_began([&begin, &agent, &read].into_iter(), pg), Some("Claude Code".into()));
    assert_eq!(agent_began([&begin, &agent, &mine].into_iter(), pg), None, "your write makes it shared: yours to end");
    assert_eq!(agent_began([&your_begin, &agent].into_iter(), pg), None, "you began it");
    assert_eq!(agent_began([&agent, &read].into_iter(), pg), None, "no BEGIN: Jnana's or Confirm commits' transaction");
    assert_eq!(agent_began([&begin, &agent].into_iter(), Engine::Oracle), None, "Oracle's BEGIN is a block");
    assert!(TerminalTab::input_begins_txn("begin; update t set a = 1 where id = 1; commit;", pg));
    assert!(TerminalTab::input_begins_txn("START TRANSACTION;\nDELETE FROM t WHERE id = 1;\nCOMMIT;", Engine::MySql));
    assert!(!TerminalTab::input_begins_txn("update t set a = 1 where id = 1; commit;", pg));

    // Phase 19: a write with the agent's Autocommit off opens its own
    // transaction (no Commit bar, its COMMIT ends it), on Oracle too.
    let mut manual = block(7, "UPDATE t SET a = 3 WHERE id = 1", block::RunBy::Agent, false);
    manual.agent.as_mut().unwrap().autocommit = Some(false);
    assert_eq!(agent_began([&manual, &read].into_iter(), pg), Some("Claude Code".into()));
    assert_eq!(agent_began([&manual].into_iter(), Engine::Oracle), Some("Claude Code".into()));
    assert_eq!(agent_began([&manual, &mine].into_iter(), pg), None, "your write makes it yours to end");
    let mut auto = manual.clone();
    auto.agent.as_mut().unwrap().autocommit = Some(true);
    assert_eq!(agent_began([&auto].into_iter(), pg), None, "Autocommit on: Jnana's COMMIT ends it");
}

/// Live check: the waiting bar names the agent by its registered name,
/// never its client's.
#[test]
fn the_waiting_bar_names_the_agent() {
    assert_eq!(waiter_name("Claude Code", Some("Claude Code"), Some("Qa19Bot")), "Qa19Bot");
    assert_eq!(waiter_name("Qa19Bot", Some("Claude Code"), Some("Qa19Bot")), "Qa19Bot");
    assert_eq!(waiter_name("Codex", Some("Claude Code"), Some("Qa19Bot")), "Codex", "another agent keeps its name");
    assert_eq!(waiter_name("Claude Code", Some("Claude Code"), None), "Claude Code", "no registered name yet");
}

/// Live check: the waiting bar's Commit and Roll back join the one
/// write as "your Commit · time" / "your Roll back · time".
#[test]
fn the_bars_end_notes_say_yours() {
    assert_eq!(end_note(None, Some(false), "19:05:58"), "your Roll back · 19:05:58");
    assert_eq!(end_note(None, Some(true), "19:05:58"), "your Commit · 19:05:58");
    assert_eq!(end_note(None, None, "19:05:58"), "typed by you · 19:05:58");
    assert_eq!(end_note(Some("Qa19Bot"), None, "19:05:58"), "sent by Qa19Bot · 19:05:58");
}

/// Phase 19: each agent's Autocommit starts as the connection's
/// setting, is its own once set, and can't change while its own
/// transaction is open.
#[test]
fn an_agents_autocommit_starts_from_the_connection() {
    let mut set = HashMap::new();
    assert!(autocommit_of(&set, "Claude Code", false), "Confirm commits off: Autocommit");
    assert!(!autocommit_of(&set, "Claude Code", true), "Confirm commits on: manual commit");
    set.insert("Claude Code".to_string(), false);
    assert!(!autocommit_of(&set, "Claude Code", false), "its own, whatever the connection's");
    assert!(autocommit_of(&set, "Codex", false), "another agent keeps the connection's");
    assert!(autocommit_refusal(Some("Claude Code"), "Claude Code").is_some_and(|m| m.contains("COMMIT or ROLLBACK first")));
    assert_eq!(autocommit_refusal(Some("Codex"), "Claude Code"), None);
    assert_eq!(autocommit_refusal(None, "Claude Code"), None);
}

#[test]
fn only_a_transaction_begun_on_purpose_waits_for_you() {
    for s in ["BEGIN", "begin;", "BEGIN WORK", "START TRANSACTION", "SET TRANSACTION READ WRITE", "BEGIN ISOLATION LEVEL SERIALIZABLE"] {
        assert!(begins_txn(s), "{s}");
    }
    for s in ["BEGIN UPDATE t SET a = 1; END;", "BEGIN NULL; END;", "UPDATE t SET a = 1", "COMMIT"] {
        assert!(!begins_txn(s), "{s}");
    }
}

#[test]
fn a_question_says_how_many_statements_after_it_were_not_run() {
    assert_eq!(not_run_line(1), "1 statement after it not run.");
    assert_eq!(not_run_line(3), "3 statements after it not run.");
    assert_ne!(ConfirmAnswer::RunAnyway, ConfirmAnswer::Esc);
}

/// MariaDB retest: the block says how its question was answered, so a
/// later look tells a click from a key, and Esc from another run.
#[test]
fn a_question_s_block_says_how_it_was_answered() {
    use ConfirmAnswer::{Esc, RunAnyway};
    assert_eq!(ConfirmBy::Click.line(RunAnyway), "Run anyway · you, button");
    assert_eq!(ConfirmBy::Key.line(RunAnyway), "Run anyway · you, Enter on the focused Run anyway button");
    assert_eq!(ConfirmBy::Esc.line(Esc), "Not run · Esc");
    assert_eq!(ConfirmBy::Click.line(Esc), "Not run · you chose Cancel");
    assert_eq!(ConfirmBy::Key.line(Esc), "Not run · you chose Cancel (Enter on it)");
    assert_eq!(ConfirmBy::OtherRun.line(Esc), "Not run · you ran something else while Jnana asked");
    assert_eq!(ConfirmBy::Agent.line(Esc), "Not run · the agent's stop left it");
    // Every way of leaving it says Not run; only the button says Run anyway.
    for by in [ConfirmBy::Click, ConfirmBy::Key, ConfirmBy::Esc, ConfirmBy::OtherRun, ConfirmBy::Agent] {
        assert!(by.line(Esc).starts_with("Not run · "), "{by:?}");
    }
}

#[test]
fn an_unterminated_statement_keeps_the_agent_s_name() {
    let sent = vec!["Ids without terminator".to_string()];
    assert_eq!(unended_name(&sent, 0, "Claude Code"), Some(BlockName::new("Ids without terminator", block::NameBy::Agent("Claude Code".into()))));
    let two = vec!["First".to_string(), "Second".to_string()];
    assert_eq!(unended_name(&two, 1, "Claude Code").map(|n| n.text), Some("Second".into()), "the one after those that ran");
    assert_eq!(unended_name(&two, 2, "Claude Code"), None);
    assert_eq!(unended_name(&["  ".into()], 0, "Claude Code"), None);
}

#[test]
fn an_agent_s_input_without_a_terminator_is_an_error_not_an_empty_ok() {
    for engine in [Engine::Oracle, Engine::Postgres, Engine::MySql] {
        let c = jnana_db::console::Console::new(engine);
        assert_eq!(c.completeness("SELECT id FROM jnana_o"), Completeness::NeedMore, "{engine:?}");
        assert_eq!(c.completeness("SELECT id FROM jnana_o;"), Completeness::Complete, "{engine:?}");
    }
    assert_eq!(
        no_terminator_text(Engine::Oracle),
        "No terminator: the last statement didn't run and nothing was kept; add ; at the end, or a line holding only / after a PL/SQL block."
    );
    assert_eq!(no_terminator_text(Engine::Postgres), "No terminator: the last statement didn't run and nothing was kept; add ; at the end.");
    // The next run starts clean: a typed input leaves nothing in the
    // SQL*Plus buffer, and a bare / then has nothing to run.
    let mut c = jnana_db::console::Console::new(Engine::Oracle);
    assert!(c.parse("SELECT id FROM jnana_o").is_empty());
    assert!(matches!(c.parse("/").as_slice(), [Step::Error(e)] if e.starts_with("SP2-0103")), "nothing kept");
}

#[test]
fn ddl_in_an_open_transaction_says_it_would_commit_it_first() {
    assert_eq!(
        implicit_commit_text("ALTER TABLE", "Local Oracle", Some((2, false))),
        "ALTER TABLE commits by itself: it would commit the open transaction (2 writes) first."
    );
    assert_eq!(
        implicit_commit_text("ALTER TABLE", "Local Oracle", Some((0, true))),
        "ALTER TABLE commits by itself: it would commit the open transaction (writes not counted) first."
    );
    assert_eq!(implicit_commit_text("ALTER TABLE", "Local Oracle", None), "ALTER TABLE commits at once on Local Oracle; it can't be rolled back.");
}

#[test]
fn truncate_says_it_empties_the_table_and_whether_it_can_be_undone() {
    assert_eq!(unbounded_text("TRUNCATE", Some("orders"), Engine::Postgres), "TRUNCATE empties orders: every row goes. It can be undone until COMMIT.");
    assert_eq!(unbounded_text("truncate", Some("orders"), Engine::MySql), "TRUNCATE empties orders: every row goes. It can't be rolled back.");
    assert_eq!(unbounded_text("TRUNCATE", None, Engine::Oracle), "TRUNCATE empties the table: every row goes. It can't be rolled back.");
    assert_eq!(unbounded_text("DELETE", Some("orders"), Engine::Postgres), "DELETE has no WHERE: it changes every row of orders.");
}

#[test]
fn a_connect_that_hangs_fails_with_why_and_how_to_retry() {
    let own = connect_timeout_text("Local Oracle", false, CONNECT_TIMEOUT);
    assert_eq!(
        own,
        "the terminal's own connection to Local Oracle didn't open within 25 s (no answer from the server). Focus the prompt or run again to retry."
    );
    assert!(connect_timeout_text("Local Oracle", true, CONNECT_TIMEOUT).starts_with("Local Oracle didn't connect within 25 s."));
    assert!(CONNECT_TIMEOUT < Duration::from_secs(30), "under the agent tools' open wait");
}

#[test]
fn a_run_stopped_before_the_connection_opened_says_so() {
    assert_eq!(not_connected_text("Local Oracle", None), "Not run: the terminal's connection to Local Oracle hadn't opened yet.");
    assert_eq!(
        not_connected_text("Local Oracle", Some("timed out")),
        "Not run: the terminal's connection to Local Oracle didn't open: timed out"
    );
}

#[test]
fn the_keychain_wait_shows_only_while_connecting_waits_for_it() {
    assert_eq!(keychain_line(true, false, false), Some(jnana_connections::KEYCHAIN_WAIT));
    // The next status change clears the registry's wait: the line goes.
    assert_eq!(keychain_line(false, false, false), None);
    assert_eq!(keychain_line(true, true, false), None, "connected");
    assert_eq!(keychain_line(true, false, true), None, "held for Connect");
    #[cfg(target_os = "macos")]
    assert_eq!(jnana_connections::KEYCHAIN_WAIT, "Waiting for macOS keychain access (answer the keychain prompt)");
}

#[test]
fn psql_o_writes_the_output_alone_and_the_others_echo() {
    assert_eq!(spool_text("shop=#", "select 1;", " ?column?", false).as_deref(), Some(" ?column?"));
    assert_eq!(spool_text("shop=#", "\\set x 1", "", false), None, "psql writes nothing for no output");
    assert_eq!(spool_text("SQL>", "select 1 from dual;", "1", true).as_deref(), Some("SQL> select 1 from dual;\n1"));
}

#[test]
fn ran_as_and_its_continuation_lines_are_counted() {
    assert_eq!(ran_as_lines(&["Ran as: select 42", " ?column?", "----------"]), 1);
    assert_eq!(ran_as_lines(&["Ran as: select *", "        from t", "ID"]), 2);
    assert_eq!(ran_as_lines(&[" ?column?", "Ran as: x"]), 0);
    assert_eq!(ran_as_lines(&[]), 0);
}

#[test]
fn server_time_counts_each_statement_once() {
    let ms = Duration::from_millis;
    assert_eq!(server_time([("select 1", ms(3))]), ms(3));
    // A CALL's further result sets repeat the CALL's own time.
    assert_eq!(server_time([("CALL p()", ms(5)), ("CALL p()", ms(5)), ("CALL p()", ms(5))]), ms(5));
    // A group: the step stands for the group, the rest bring their own.
    assert_eq!(server_time([("select 1; select 2", ms(2)), ("select 2", ms(4))]), ms(6));
    assert_eq!(server_time(Vec::<(&str, Duration)>::new()), Duration::ZERO);
}

#[test]
fn the_first_failing_part_decides_and_the_worst_mark_wins() {
    // `select 1 as a; select bad //`: the first part ran, the second failed.
    assert_eq!(fold_parts(Mark::Ok, "go on", [(Mark::Error, "stop")]), (Mark::Error, "stop"));
    // A CALL's further sets and its Query OK: nothing changes.
    assert_eq!(fold_parts(Mark::Ok, "go on", [(Mark::Ok, "a"), (Mark::Ok, "b")]), (Mark::Ok, "go on"));
    // Only the first failure counts.
    assert_eq!(fold_parts(Mark::Ok, "go on", [(Mark::Error, "first"), (Mark::Error, "second")]), (Mark::Error, "first"));
    // The statement failed itself: its own next step stays.
    assert_eq!(fold_parts(Mark::Error, "own", [(Mark::Error, "part")]), (Mark::Error, "own"));
    assert_eq!(fold_parts(Mark::Ok, "go on", Vec::<(Mark, &str)>::new()), (Mark::Ok, "go on"));
}

#[test]
fn the_worst_mark_wins() {
    assert_eq!(worse(Mark::Ok, Mark::Refused), Mark::Refused);
    assert_eq!(worse(Mark::Error, Mark::Refused), Mark::Error);
    assert_eq!(worse(Mark::Error, Mark::Cancelled), Mark::Cancelled);
}
