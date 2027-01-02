//! Headless tests of the block model: recorded errors and sent text, who ran
//! a block, copy formats and paging, margin states, show-as forms, run timing.
//!
//! Not here: transaction-joining tests (`join_tests.rs`) and the transaction
//! line (`line_tests.rs`).

use super::*;

fn result(sql: &str, outcome: jnana_db::Outcome) -> jnana_db::StatementResult {
    jnana_db::StatementResult {
        sql: sql.into(),
        outcome,
        elapsed: Duration::ZERO,
        error_kind: None,
        note: None,
        kind: jnana_db::StatementKind::Read,
        warnings: 0,
        sent: None,
    }
}

#[test]
fn a_rewritten_statement_keeps_what_was_sent_for_the_agent() {
    let mut b = Block::new(1, "SQL>".into(), "SELECT id FROM jnana_o LIMIT 1;".into());
    let typed = "SELECT id FROM jnana_o LIMIT 1";
    let sent = "SELECT id FROM jnana_o FETCH FIRST 1 ROWS ONLY";
    b.record_sent(&jnana_db::StatementResult { sent: Some(sent.into()), ..result(typed, jnana_db::Outcome::Affected(0)) });
    // Sent as typed (or no rewrite): nothing to note.
    b.record_sent(&result("SELECT 1 FROM dual", jnana_db::Outcome::Affected(0)));
    b.record_sent(&jnana_db::StatementResult { sent: Some("SELECT 2 FROM dual".into()), ..result("SELECT 2 FROM dual", jnana_db::Outcome::Affected(0)) });
    assert_eq!(b.ran_as, vec![RanAs { statement: typed.into(), sent: sent.into() }]);
    assert_eq!(b.agent_output(200).ran_as, b.ran_as, "the agent's answer carries it");
    // Saved and read back with the block.
    let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
    assert_eq!(back.ran_as, b.ran_as);
}

#[test]
fn a_savepoint_run_keeps_the_duplicate_key_not_the_aborted_transaction() {
    let pg = jnana_db::Engine::Postgres;
    let mut b = Block::new(1, "shop=#".into(), "savepoint run".into());
    let ok = |sql: &str| result(sql, jnana_db::Outcome::Affected(1));
    let aborted = "ERROR 25P02: current transaction is aborted, commands ignored until end of transaction block";
    for r in [
        ok("SAVEPOINT sp_user"),
        ok("INSERT INTO t VALUES (1)"),
        result(
            "INSERT INTO t VALUES (1)",
            jnana_db::Outcome::Error("ERROR 23505: duplicate key value violates unique constraint \"t_pkey\"\nDETAIL: Key (id)=(1) already exists.".into()),
        ),
        result("INSERT INTO t VALUES (2)", jnana_db::Outcome::Error(aborted.into())),
        result("UPDATE t SET id = 3", jnana_db::Outcome::Error(aborted.into())),
        ok("ROLLBACK TO SAVEPOINT sp_user"),
    ] {
        b.record_error(&r, pg);
    }
    let e = b.db_error.expect("the failure is kept");
    assert_eq!(e.sqlstate.as_deref(), Some("23505"));
    assert_eq!(e.detail.as_deref(), Some("Key (id)=(1) already exists."));
}

#[test]
fn a_failed_postgres_statement_keeps_its_sqlstate() {
    let pg = jnana_db::Engine::Postgres;
    let mut b = Block::new(1, "shop=>".into(), "SELECT * FROM nope;".into());
    let failed = result(
        "SELECT * FROM nope",
        jnana_db::Outcome::Error("ERROR 42P01: relation \"nope\" does not exist\nHINT: Check the schema.".into()),
    );
    b.record_error(&failed, pg);
    let e = b.db_error.as_ref().expect("the error is kept");
    assert_eq!(e.sqlstate.as_deref(), Some("42P01"));
    assert_eq!(e.hint.as_deref(), Some("Check the schema."));
    // A later statement that ran keeps the error; nothing is saved.
    b.record_error(&result("SELECT 1", jnana_db::Outcome::Affected(0)), pg);
    assert_eq!(b.db_error.as_ref().and_then(|e| e.sqlstate.as_deref()), Some("42P01"));
    // The driver's position line isn't part of what's kept as text.
    let mut c = Block::new(2, "shop=>".into(), "SELECT nope;".into());
    c.record_error(&result("SELECT nope", jnana_db::Outcome::Error("ERROR 42703: column \"nope\" does not exist\nPOSITION: 8".into())), pg);
    let e = c.db_error.expect("kept");
    assert_eq!(e.message, "column \"nope\" does not exist");
    assert_eq!(e.position, Some(7));
    // A later failure doesn't replace the first.
    b.record_error(&result("SELECT 2", jnana_db::Outcome::Error("ERROR 22012: division by zero".into())), pg);
    assert_eq!(b.db_error.as_ref().and_then(|e| e.sqlstate.as_deref()), Some("42P01"));
    let saved = serde_json::to_string(&b).unwrap();
    assert!(!saved.contains("42P01"));
    let back: Block = serde_json::from_str(&saved).unwrap();
    assert_eq!(back.db_error, None);
}

#[test]
fn a_write_s_returned_rows_are_the_rows_it_changed() {
    let pg = jnana_db::Engine::Postgres;
    let returned = || {
        jnana_db::Outcome::Rows(jnana_db::ResultSet {
            columns: vec![jnana_db::Column::new("id", "int4")],
            cells: vec![Some("2".into()), Some("4".into())],
            truncated: false,
        })
    };
    let update = "UPDATE t SET status = 'paid' WHERE id IN (2, 4) RETURNING id";
    assert_eq!(rows_changed_by(&returned(), update, pg), Some(2));
    assert_eq!(rows_changed_by(&jnana_db::Outcome::Affected(3), "DELETE FROM t", pg), Some(3));
    assert_eq!(rows_changed_by(&returned(), "SELECT id FROM t", pg), None, "a read changes nothing");
    // QA pass 2: code blocks report no count; never "Changed 0 rows".
    let zero = jnana_db::Outcome::Affected(0);
    assert_eq!(rows_changed_by(&zero, "DO $$ BEGIN UPDATE t SET x = 1; END $$;", pg), None);
    assert_eq!(rows_changed_by(&zero, "call refresh_totals();", pg), None);
    assert_eq!(rows_changed_by(&zero, "BEGIN\n  UPDATE t SET x = 1;\nEND;", jnana_db::Engine::Oracle), None);
    assert!(!super::runs_code("BEGIN;"), "a transaction's BEGIN is not code");
    assert!(!super::runs_code("begin transaction;"));
}

#[test]
fn a_transaction_s_blocks_keep_how_it_ended() {
    let at = |id: u64, open: bool| {
        let mut b = Block::new(id, "shop=>".into(), String::new());
        b.at = Some(BlockAt { txn: if open { TxnShown::Open { writes: 1, uncounted: false } } else { TxnShown::Idle }, ..Default::default() });
        b
    };
    // SELECT, UPDATE (opens it), ROLLBACK (inside): the UPDATE and the
    // ROLLBACK are its blocks.
    let blocks = vec![at(1, false), at(2, false), at(3, true)];
    assert_eq!(txn_span(&blocks), 1..3);
    // Rolled back automatically right after the write: the write alone.
    assert_eq!(txn_span(&blocks[..2]), 1..2);
    // BEGIN, UPDATE, SELECT, COMMIT: back to the BEGIN.
    let blocks = vec![at(1, false), at(2, true), at(3, true), at(4, true)];
    assert_eq!(txn_span(&blocks), 0..4);
    // Never back into a transaction that already ended.
    let mut blocks = vec![at(1, true), at(2, true)];
    blocks[0].txn_end = Some(TxnEnd { committed: true, at: "17:40".into(), by: None });
    assert_eq!(txn_span(&blocks), 1..2);
    assert_eq!(txn_span(&[]), 0..0);
    let you = |committed| TxnEnd { committed, at: "17:43".into(), by: Some("you".into()) };
    assert_eq!(you(false).line(), "Rolled back at 17:43 · by you · nothing from it was saved");
    assert_eq!(you(true).line(), "Saved · committed 17:43 · by you");
    assert_eq!(TxnEnd { committed: false, at: "15:58".into(), by: None }.line(), "Rolled back at 15:58 · automatically · nothing from it was saved");
    // Jnana's automatic COMMIT under the agent's allowance credits Jnana.
    let mut write = at(1, true);
    write.txn_end = Some(TxnEnd { committed: true, at: "17:44".into(), by: Some("Jnana, under Always allow commits for Claude Code".into()) });
    assert_eq!(write.txn_line().as_deref(), Some("Saved · committed 17:44 · by Jnana, under Always allow commits for Claude Code"));
    assert_eq!(at(2, false).txn_line(), None);
    assert_eq!(write.sent_by(), None);
}

#[test]
fn data_rows_skip_headings_rules_and_footer() {
    let mut b = Block::new(1, "shop=>".into(), "SELECT".into());
    let out = |t: &str| Line { kind: LineKind::Out, text: t.into(), link: None, look: Look::Plain, spans: vec![], shown_only: false, drawn: None, row: None };
    b.lines = vec![out(" a | b"), Line { look: Look::HeaderRule, ..out("---+---") }, out(" 1 | x"), out(" 2 | y"), out("(2 rows)")].into();
    assert_eq!(b.data_rows(), vec![2, 3]);
    let border = |t: &str| Line { look: Look::Border, ..out(t) };
    b.lines = vec![border("+---+"), out("| a |"), border("+---+"), out("| 1 |"), border("+---+"), out("1 row in set (0.00 sec)")].into();
    assert_eq!(b.data_rows(), vec![3]);
}

#[test]
fn old_blocks_read_their_kind() {
    let mut b = Block::new(1, String::new(), String::new());
    assert_eq!(b.by(), RunBy::You);
    b.from_settings = true;
    assert_eq!(b.by(), RunBy::Jnana);
    b.agent = Some(BlockAgent { name: "Claude Code".into(), reason: "r".into(), step: None, from_history: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: None, display: None, autocommit: None });
    assert_eq!(b.by(), RunBy::Agent);
    assert_eq!(b.agent.as_ref().unwrap().shown_name(), "Claude Code", "a block from before 17i shows the program");
    b.agent.as_mut().unwrap().display = Some("RaviBot".into());
    assert_eq!(b.agent.as_ref().unwrap().shown_name(), "RaviBot");
    let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
    assert_eq!(back.agent.as_ref().map(|a| (a.name.as_str(), a.shown_name())), Some(("Claude Code", "RaviBot")), "the key and the name are both kept");
    b.run_by = RunBy::Assisted;
    assert_eq!(b.by(), RunBy::Assisted);
    // Board AN8: the faded attribution line, never part of its SQL.
    b.finished = Some(chrono::Local::now());
    let note = b.assisted_note().expect("an assisted block says who wrote it");
    assert!(note.starts_with("-- written by RaviBot · run by you · "), "by its registered name: {note}");
    assert!(!b.copy(CopyPart::Statement).contains("written by"), "Copy leaves it out");
    assert_eq!(RunBy::from_word("assisted"), Some(RunBy::Assisted));
    assert_eq!(RunBy::Assisted.label("Claude Code"), "You + Claude");
}

#[test]
fn a_code_run_step_says_its_run_s_numbers_and_is_kept_with_its_block() {
    let tag = super::CodeRunStep::new("c4", 6);
    assert_eq!(tag.label(), "code run c4, step 6");
    assert_eq!(tag.margin_label(), "c4 · step 6", "phase 18: the margin's short form");
    assert_eq!(super::CodeRunStep::step_label(Some(&tag), Some(263)).as_deref(), Some("code run c4, step 6"), "one number pair");
    assert_eq!(super::CodeRunStep::step_label(None, Some(263)).as_deref(), Some("Step 263"));
    assert_eq!(super::CodeRunStep::step_label(None, None), None);
    let mut b = Block::new(3, "p".into(), "select 1;".into());
    b.agent = Some(BlockAgent { name: "RaviBot".into(), reason: "r".into(), step: Some(263), from_history: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: Some(tag.clone()), display: None, autocommit: None });
    let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
    assert_eq!(back.agent.and_then(|a| a.code_run), Some(tag));
    // Blocks saved before 17d read with no run.
    b.agent.as_mut().unwrap().code_run = None;
    let json = serde_json::to_string(&b).unwrap();
    assert!(!json.contains("code_run"), "{json}");
    let old: Block = serde_json::from_str(&json).unwrap();
    assert_eq!(old.agent.and_then(|a| a.code_run), None);
}

#[test]
fn names_are_kept_and_old_blocks_have_none() {
    let old: Block = serde_json::from_str(r#"{"id":1,"prompt":"p","input":"select 1;","mark":"Ok","lines":[]}"#).unwrap();
    assert_eq!(old.name, None);
    let mut b = Block::new(2, "p".into(), "select 1;".into());
    b.name = Some(BlockName { was: Some("Old".into()), ..BlockName::new("Orders this week", NameBy::Agent("Claude Code".into())) });
    let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
    assert_eq!(back.name, b.name);
    assert_eq!(back.name(), Some("Orders this week"));
    assert_eq!(NameBy::Agent("Claude Code".into()).word(), "Claude Code");
    assert_eq!((NameBy::Jnana.word(), NameBy::User.word()), ("jnana", "user"));
}

fn table() -> Table {
    Table {
        columns: vec!["id".into(), "name".into()],
        types: Vec::new(),
        rows: vec![vec![Some("1".into()), Some("a, \"b\"".into())], vec![Some("2".into()), None]].into(),
        stand_ins: Vec::new(),
        engine: None,
        cut: false,
    }
}

/// A block keeps and copies a stand-in's words, never its mark, writes no
/// INSERT of it, and gives the mark back to its grid.
#[test]
fn a_stand_in_leaves_a_block_without_its_mark() {
    let result = jnana_db::ResultSet {
        columns: vec![jnana_db::Column::new("id", "int4"), jnana_db::Column::new("doc", "text")],
        cells: vec![Some("1".into()), Some(jnana_db::not_shown("9000 characters of text").into()), Some("2".into()), Some("b".into())],
        truncated: false,
    };
    let t = Table::from_result(&result);
    let saved = serde_json::to_string(&t).expect("saved");
    for text in [t.to_tsv(), t.to_csv(), t.to_raw(), t.to_json(), t.to_markdown(), t.to_insert("t"), saved] {
        assert!(!text.contains(jnana_db::STAND_IN), "{text}");
    }
    let inserts = t.to_insert("t");
    assert!(inserts.starts_with("-- 1 row was left out") && !inserts.contains("<not shown"), "{inserts}");
    assert!(t.to_result_set().cell(0, 1).is_some_and(jnana_db::is_stand_in));
}

/// The terminal's grid gets only the first rows until "Show all".
#[test]
fn a_limited_grid_gets_only_its_first_rows() {
    let t = table();
    assert_eq!(t.first_rows_result_set(1).row_count(), 1);
    assert_eq!(t.first_rows_result_set(1).cell(0, 0), Some("1"));
    assert_eq!(t.first_rows_result_set(usize::MAX).row_count(), 2);
    assert_eq!(t.to_result_set().row_count(), 2);
}

#[test]
fn nulls_and_rules_are_faint() {
    let text = |s: &str| faint_ranges(s).into_iter().map(|(r, f)| (s[r].to_string(), f)).collect::<Vec<_>>();
    assert_eq!(text(" 199871 │ (null) │ pending"), [("│".into(), Faint::Rule), ("(null)".into(), Faint::Null), ("│".into(), Faint::Rule)]);
    assert_eq!(text("| 3381 | NULL | Pune |").iter().filter(|(_, f)| *f == Faint::Null).count(), 1);
    assert!(text("NULLABLE NOT_NULL").is_empty(), "only the word NULL");
    assert_eq!(text("-------- ----------"), [("-------- ----------".into(), Faint::Rule)]);
    assert_eq!(text("────────┼────"), [("────────┼────".into(), Faint::Rule)]);
    assert!(text("-- vertical output: on (--vertical)").is_empty());
}

#[test]
fn copy_formats() {
    let t = table();
    assert_eq!(t.to_tsv(), "id\tname\n1\ta, \"b\"\n2\t");
    assert_eq!(t.to_csv(), "id,name\n1,\"a, \"\"b\"\"\"\n2,");
    assert_eq!(t.to_markdown(), "| id | name |\n| --- | --- |\n| 1 | a, \"b\" |\n| 2 | NULL |");
}

#[test]
fn an_old_result_lets_its_rows_go_and_keeps_its_outcome() {
    let mut b = Block::new(1, "shop=>".into(), "SELECT".into());
    b.mark = Mark::Ok;
    b.statements = vec!["SELECT".into()];
    b.lines = vec![Line::out(" ?column? "), Line::out("(1 row)")].into();
    b.table = Some(table());
    let outcome = b.outcome_word();
    b.drop_rows();
    assert!(b.table.is_none());
    assert_eq!(b.outcome_word(), outcome);
    assert_eq!(b.statements, ["SELECT"]);
    let copied = b.copy(CopyPart::Result(CopyFormat::Tsv));
    assert!(copied.contains("gone to save memory") && !copied.contains("?column?"), "{copied}");
    // Once: the line isn't added again.
    let lines = b.lines.len();
    b.drop_rows();
    assert_eq!(b.lines.len(), lines);
}

#[test]
fn a_long_watch_keeps_its_latest_lines_and_says_so() {
    let mut b = Block::new(1, "shop=>".into(), "SELECT 1 \\watch".into());
    b.lines = (0..10).map(|i| Line::out(i.to_string())).collect();
    b.keep_last_lines(3);
    b.lines.push(Line::out("10"));
    b.keep_last_lines(3);
    let text: Vec<&str> = b.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(text[0].contains("not kept"), "{text:?}");
    assert_eq!(&text[1..], ["8", "9", "10"]);
    // A copy shares the lines until one of them changes.
    let copy = b.clone();
    assert!(std::ptr::eq(b.lines.as_slice(), copy.lines.as_slice()));
}

#[test]
fn copy_parts() {
    let mut b = Block::new(1, "nfs=>".into(), "select 1;\n".into());
    b.lines = vec![Line::out(" ?column? "), Line::out("(1 row)")].into();
    b.table = Some(table());
    assert_eq!(b.copy(CopyPart::Statement), "select 1;");
    assert_eq!(b.copy(CopyPart::Result(CopyFormat::Text)), " ?column? \n(1 row)");
    assert!(b.copy(CopyPart::Both(CopyFormat::Csv)).starts_with("select 1;\n\nid,name"));
}

#[test]
fn paging_inside_a_block() {
    let mut b = Block::new(1, String::new(), String::new());
    b.lines = (0..450).map(|i| Line::out(i.to_string())).collect();
    assert_eq!(b.visible().0.len(), PAGE_LINES);
    assert_eq!(b.visible().1, 250);
    b.show_more();
    b.show_more();
    assert_eq!(b.visible().1, 0);
}

#[test]
fn the_rail_runs_from_the_opening_statement_to_the_end() {
    let open = TxnShown::Open { writes: 1, uncounted: false };
    let mk = |id: u64, txn: TxnShown| {
        let mut b = Block::new(id, String::new(), String::new());
        b.at = Some(BlockAt { txn, ..Default::default() });
        b
    };
    // BEGIN, UPDATE, a failing statement, ROLLBACK, SELECT.
    let blocks = vec![mk(1, TxnShown::Idle), mk(2, open), mk(3, open), mk(4, TxnShown::Failed), mk(5, TxnShown::Idle)];
    assert_eq!(
        rails(&blocks, TxnShown::Idle),
        [
            (TxnShown::Idle, open),
            (open, open),
            (open, TxnShown::Failed),
            (TxnShown::Failed, TxnShown::Idle),
            (TxnShown::Idle, TxnShown::Idle)
        ]
    );
    // The last block takes the terminal's transaction now; old blocks have none.
    let old = Block::new(6, String::new(), String::new());
    assert_eq!(rails(&[old], open), [(TxnShown::Idle, open)]);
}

/// C2 (the user's call): with Autocommit ticked, a write (yours or an
/// agent's) ends with "-- committed by Autocommit · its time"; reads,
/// failures, a transaction someone ended and old blocks get none, and
/// the line is never part of the block's SQL.
#[test]
fn an_autocommitted_write_ends_with_its_comment_line() {
    const PG: jnana_db::Engine = jnana_db::Engine::Postgres;
    let at = chrono::Local::now();
    let mk = |sql: &str, mark: Mark| {
        let mut b = Block::new(1, String::new(), sql.into());
        b.statements = sql.split_inclusive(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        b.mark = mark;
        b.finished = Some(at);
        b.autocommit = true;
        b
    };
    let state = |b: &Block| txn_state(b, b.writes(PG), TxnShown::Idle).0;
    let line = format!("-- committed by Autocommit · {}", at.format("%H:%M:%S"));
    let update = mk("update t set a = 1 where id = 1;", Mark::Ok);
    assert_eq!(update.autocommit_note(state(&update), update.writes(PG)), Some(line.clone()), "your write");
    let mut agent = update.clone();
    agent.run_by = RunBy::Agent;
    agent.agent = Some(BlockAgent { name: "Qa21Bot".into(), reason: "r".into(), step: None, from_history: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: None, display: None, autocommit: None });
    assert_eq!(agent.autocommit_note(state(&agent), agent.writes(PG)), Some(line.clone()), "the agent's write alike");
    let several = mk("select 1; update t set a = 2; select 2;", Mark::Ok);
    assert_eq!(several.autocommit_note(state(&several), several.writes(PG)), Some(line.clone()), "one line for an entry with a write");
    let select = mk("select 1;", Mark::Ok);
    assert_eq!(select.autocommit_note(state(&select), select.writes(PG)), None, "a read: none");
    let failed = mk("update t set a = 1;", Mark::Error);
    assert_eq!(failed.autocommit_note(state(&failed), failed.writes(PG)), None, "a failed write: none");
    let mut old = update.clone();
    old.autocommit = false;
    assert_eq!(old.autocommit_note(state(&old), old.writes(PG)), None, "Autocommit unticked, or saved before: none");
    let open = TxnShown::Open { writes: 1, uncounted: false };
    assert_eq!(update.autocommit_note(txn_state(&update, true, open).0, true), None, "in an open transaction: none");
    // Never SQL: Copy statement is the input as sent.
    assert_eq!(update.copy(CopyPart::Statement), "update t set a = 1 where id = 1;");
}

#[test]
fn statuses_follow_the_write_and_its_transaction() {
    // Phase 19, board "Query statuses".
    let open = TxnShown::Open { writes: 1, uncounted: false };
    let mk = |sql: &str, mark: Mark| {
        let mut b = Block::new(1, String::new(), sql.into());
        b.statements = vec![sql.into()];
        b.mark = mark;
        b
    };
    let update = mk("update t set a = 1", Mark::Ok);
    let select = mk("select 1", Mark::Ok);
    use TxnState::*;
    // Outside a transaction both autocommit; only the write has a bar.
    assert_eq!(txn_state(&update, true, TxnShown::Idle), (Some(Autocommitted), Some(WriteBar::Wrote)));
    assert_eq!(txn_state(&select, false, TxnShown::Idle), (Some(Autocommitted), None));
    // Inside your open transaction.
    assert_eq!(txn_state(&update, true, open), (Some(Uncommitted), Some(WriteBar::Wrote)));
    // 13 Dec: a read inside it carries the transaction's bar (no state word change).
    assert_eq!(txn_state(&select, false, open), (Some(InTransaction), Some(WriteBar::Span(SpanTone::Wrote))));
    assert_eq!(txn_state(&mk("begin", Mark::Ok), false, open).1, Some(WriteBar::Span(SpanTone::Wrote)), "BEGIN opens the bracket");
    assert_eq!(txn_state(&mk("select x", Mark::Error), false, TxnShown::Failed).1, Some(WriteBar::Span(SpanTone::Failed)));
    // PostgreSQL aborted it: earlier writes can't commit.
    assert_eq!(txn_state(&update, true, TxnShown::Failed), (Some(CantCommit), Some(WriteBar::Failed)));
    // Failed: a write keeps its bar, red.
    assert_eq!(txn_state(&mk("update t set a = 1", Mark::Error), true, open), (Some(Failed), Some(WriteBar::Failed)));
    assert_eq!(txn_state(&mk("select x", Mark::Error), false, TxnShown::Idle), (Some(Failed), None));
    // Ended: committed by you, rolled back, an agent's own commit.
    let ended = |b: &Block, committed: bool| {
        let mut b = b.clone();
        b.txn_end = Some(TxnEnd { committed, at: "17:43".into(), by: Some("you".into()) });
        b
    };
    assert_eq!(txn_state(&ended(&update, true), true, TxnShown::Idle), (Some(Committed), Some(WriteBar::Wrote)));
    assert_eq!(txn_state(&ended(&update, false), true, TxnShown::Idle), (Some(RolledBack), Some(WriteBar::RolledBack)));
    let mut agent = ended(&update, true);
    agent.run_by = RunBy::Agent;
    // Live QA (13 Dec): saved by your Commit, it says Committed.
    assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Committed));
    agent.txn_end.as_mut().unwrap().by = Some("Jnana".into());
    assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Autocommitted), "committed on Allow");
    agent.txn_end.as_mut().unwrap().by = Some(autocommit_end_by("Qa19Bot"));
    assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Autocommitted), "Jnana's COMMIT on its Autocommit");
    // QA Run 3, C10/D6: Autocommit off, it wrote, then sent `commit;`
    // itself: Committed, never Autocommitted.
    agent.txn_end.as_mut().unwrap().by = Some("Qa19Bot".into());
    assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Committed), "the agent's own COMMIT");
    // A read's In transaction line goes; COMMIT and ROLLBACK say how it ended.
    // 13 Dec: the bar stays on it, in the outcome's tone, through COMMIT or ROLLBACK.
    assert_eq!(txn_state(&ended(&select, true), false, TxnShown::Idle), (None, Some(WriteBar::Span(SpanTone::Wrote))));
    assert_eq!(txn_state(&ended(&mk("commit", Mark::Ok), true), false, TxnShown::Idle), (Some(Committed), Some(WriteBar::Span(SpanTone::Wrote))));
    assert_eq!(txn_state(&ended(&mk("rollback;", Mark::Ok), false), false, TxnShown::Idle), (Some(RolledBack), Some(WriteBar::Span(SpanTone::RolledBack))));
    // Outside a transaction a read has none.
    assert_eq!(txn_state(&select, false, TxnShown::Idle).1, None);
    // States the mark tells, and a client command that sent nothing.
    assert_eq!(txn_state(&mk("select 1", Mark::Running), false, open), (None, None));
    assert_eq!(txn_state(&Block::new(2, String::new(), "\\dt".into()), false, TxnShown::Idle), (None, None));
}

#[test]
fn the_copy_formats_and_the_header_toggle() {
    // Phase 19: the result's copy split button.
    let mut b = Block::new(1, String::new(), "select id, note from orders where id < 3;".into());
    b.statements = vec![b.input.clone()];
    b.table = Some(Table { columns: vec!["id".into(), "note".into()], types: Vec::new(), rows: vec![vec![Some("1".into()), Some("it's".into())], vec![Some("2".into()), None]].into(), stand_ins: Vec::new(), engine: None, cut: false });
    let r = |f| CopyPart::Result(f);
    assert_eq!(CopyFormat::default(), CopyFormat::Tsv, "TSV is the default");
    assert_eq!(b.copy_with(r(CopyFormat::Tsv), true), "id\tnote\n1\tit's\n2\t");
    assert_eq!(b.copy_with(r(CopyFormat::Tsv), false), "1\tit's\n2\t", "without the header row");
    assert_eq!(b.copy_with(r(CopyFormat::Csv), false), "1,it's\n2,");
    assert_eq!(
        b.copy_with(r(CopyFormat::SqlInsert), true),
        "INSERT INTO orders (id, note) VALUES ('1', 'it''s');\nINSERT INTO orders (id, note) VALUES ('2', NULL);"
    );
    assert!(b.copy_with(r(CopyFormat::Json), false).contains("\"note\": null"), "JSON names its columns either way");
    assert!(b.copy_with(r(CopyFormat::Markdown), false).starts_with("| id | note |"), "a Markdown table keeps its header");
    assert_eq!(CopyFormat::ALL.len(), 6);
}

#[test]
fn only_a_whole_rollback_ends_a_transaction() {
    assert!(is_txn_end("COMMIT"));
    assert!(is_txn_end(" rollback ; "));
    assert!(is_txn_end("end"));
    assert!(!is_txn_end("rollback to savepoint a"));
    assert!(!is_txn_end("begin"));
}

#[test]
fn block_navigation() {
    assert_eq!(step_selection(None, 3, true), Some(2));
    assert_eq!(step_selection(Some(0), 3, true), Some(0));
    assert_eq!(step_selection(Some(1), 3, false), Some(2));
    assert_eq!(step_selection(Some(2), 3, false), Some(2));
    assert_eq!(step_selection(None, 0, true), None);
}

fn show_as_table() -> Table {
    Table { columns: vec!["id".into(), "c".into()], types: Vec::new(), rows: vec![vec![Some("1".into()), None], vec![Some("2".into()), Some("DE".into())], vec![Some("2".into()), None]].into(), stand_ins: Vec::new(), engine: None, cut: false }
}

#[test]
fn forms_of_a_result() {
    let t = show_as_table;
    assert_eq!(t().to_raw(), "id|c\n1|\n2|DE\n2|");
    let json: serde_json::Value = serde_json::from_str(&t().to_json()).unwrap();
    assert_eq!(json[0]["c"], serde_json::Value::Null);
    assert_eq!(json[1]["c"], "DE");
    let s = t().summary();
    assert_eq!((s[0].distinct, s[0].nulls), (2, 0));
    assert_eq!((s[1].distinct, s[1].nulls), (1, 2));
    assert_eq!(ShowAs::parse("json"), Some(ShowAs::Json));
}

/// A new block is Raw and is saved saying so; a saved block that names no
/// form is from when the grid was the default, and stays a grid.
#[test]
fn a_new_block_is_raw_and_a_saved_one_without_a_form_stays_a_grid() {
    let block = Block::new(1, "shop=#".into(), "select 1;".into());
    assert_eq!(block.show_as, ShowAs::Table);
    let mut saved = serde_json::to_value(&block).unwrap();
    assert_eq!(saved["show_as"], "table");
    saved.as_object_mut().unwrap().remove("show_as");
    let old: Block = serde_json::from_value(saved).unwrap();
    assert_eq!(old.show_as, ShowAs::Grid);
}

/// A block saved as text alone has its long lines cut where they are, and
/// no line left out.
#[test]
fn a_saved_text_only_block_cuts_long_lines_and_drops_none() {
    let mut block = Block::new(1, "shop=#".into(), "select 1;".into());
    block.drawn_forms = false;
    let mut lines = vec![Line::out("| a note")];
    lines.extend((0..9).map(|_| Line::out("x".repeat(1 << 16))));
    block.lines = lines.into();
    let shown = block.shown_lines(PAGE_LINES);
    assert_eq!((shown.lines.len(), shown.total, shown.cut), (10, 10, true));
    assert!(shown.lines.iter().all(|l| l.text.chars().count() <= 4_001));
    assert!(block.output_text().len() > 9 << 16, "every character kept");
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Run 8: 40 ms on the server, 24 s in all: the tooltip says where
/// the rest went, by name and size.
#[test]
fn a_long_wait_says_where_it_went() {
    let t = RunTiming { server: Some(ms(40)), before_send: ms(10), answered: ms(24_140), rows: 7000, ..RunTiming::default() };
    assert_eq!(t.words(ms(24_300)).as_deref(), Some("40 ms on the server · 24.1 s between send and answer, not measured further"));
    // With the run's timestamps the wait is named by what it was.
    let phases = RunPhases { lock_wait: ms(0), db_extra: ms(20), settling: ms(2), window_wait: ms(300), ..RunPhases::default() };
    let t = RunTiming { server: Some(ms(4)), before_send: ms(1), answered: ms(326), phases, rows: 5, ..RunTiming::default() };
    assert_eq!(t.words(ms(330)).as_deref(), Some("4 ms on the server · 300 ms waiting for the window"));
    let t = RunTiming { server: Some(ms(40)), before_send: ms(5), answered: ms(60), rows: 7000, ..RunTiming::default() };
    assert_eq!(t.words(ms(3_065)).as_deref(), Some("40 ms on the server · 3.0 s showing 7,000 rows"));
    let t = RunTiming { server: Some(ms(40)), before_send: ms(2_000), answered: ms(45), rows: 1, ..RunTiming::default() };
    assert_eq!(t.words(ms(2_050)).as_deref(), Some("40 ms on the server · 2.0 s before it was sent"));
}

/// A run that waited for its connection says so by name; "before it was
/// sent" is only what is left, and a run that never waited says neither,
/// whatever an earlier statement waited (its time is not carried over).
#[test]
fn a_wait_for_the_connection_is_named_not_called_before_it_was_sent() {
    let t = RunTiming { server: Some(ms(1)), connecting: ms(33_300), before_send: ms(4), answered: ms(2), rows: 1, ..RunTiming::default() };
    assert_eq!(t.words(ms(33_310)).as_deref(), Some("33.3 s waiting for the connection to open · 1 ms on the server"));
    let t = RunTiming { server: Some(ms(1)), connecting: ms(5_000), before_send: ms(1_500), answered: ms(2), rows: 1, ..RunTiming::default() };
    assert_eq!(t.words(ms(6_510)).as_deref(), Some("5.0 s waiting for the connection to open · 1 ms on the server · 1.5 s before it was sent"));
    let t = RunTiming { server: Some(ms(1)), before_send: ms(2), answered: ms(2), rows: 1, ..RunTiming::default() };
    assert_eq!(t.words(ms(6)), None, "nothing waited: nothing to say");
    let t = RunTiming { connecting: ms(2_000), ..RunTiming::default() };
    assert_eq!(t.words(ms(2_000)).as_deref(), Some("2.0 s waiting for the connection to open"), "no server time: the wait alone");
}

/// Run 9: a call the app held while you had Preferences open: the
/// hold comes first, and is part of the wait.
#[test]
fn a_held_call_says_what_it_waited_for() {
    let held = Some((ms(7_300), "to close Preferences".to_string()));
    let t = RunTiming { server: Some(ms(6)), before_send: ms(1), answered: ms(8), rows: 3, held: held.clone(), ..RunTiming::default() };
    assert_eq!(t.words(ms(7_312)).as_deref(), Some("7.3 s waiting for you to close Preferences · 6 ms on the server"));
    let t = RunTiming { server: Some(ms(6)), before_send: ms(1), answered: ms(2_008), rows: 7000, held, ..RunTiming::default() };
    assert_eq!(t.words(ms(9_312)).as_deref(), Some("7.3 s waiting for you to close Preferences · 6 ms on the server · 2.0 s between send and answer, not measured further"));
    let t = RunTiming { held: Some((ms(7_300), "waiting for you to close Preferences".into())), ..RunTiming::default() };
    assert_eq!(t.words(ms(7_300)).as_deref(), Some("7.3 s waiting for you to close Preferences"), "no server time (a client command): the hold alone");
}

/// When the server's time is the wait, or nothing reached the server,
/// there is nothing to add.
#[test]
fn a_wait_that_is_the_server_s_time_adds_nothing() {
    let t = RunTiming { server: Some(ms(40)), before_send: ms(1), answered: ms(42), rows: 3, ..RunTiming::default() };
    assert_eq!(t.words(ms(48)), None);
    assert_eq!(RunTiming::default().words(ms(5_000)), None, "a client command: its time is the wait");
    assert_eq!(grouped(7000), "7,000");
    assert_eq!(grouped(1_234_567), "1,234,567");
    assert_eq!(grouped(999), "999");
}

/// The server's time is kept with the block and read back.
#[test]
fn a_block_keeps_its_server_time() {
    let mut b = Block::new(1, "shop=#".into(), "select 1;".into());
    b.elapsed = ms(24_300);
    b.server = Some(ms(40));
    b.took = Some("40 ms on the server · 24.1 s between send and answer, not measured further".into());
    let back: Block = serde_json::from_str(&serde_json::to_string(&b).expect("saves")).expect("reads");
    assert_eq!((back.elapsed, back.server, back.took), (ms(24_300), Some(ms(40)), b.took.clone()));
    let old: Block = serde_json::from_str(&serde_json::to_string(&Block::new(2, "p".into(), "x".into())).expect("saves")).expect("reads");
    assert_eq!(old.server, None);
}
