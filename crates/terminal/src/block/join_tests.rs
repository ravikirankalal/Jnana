//! Headless tests of how a one-write transaction's BEGIN and end join its
//! write's block, and of the margin states and fading that follow.
//!
//! Not here: tests of the block model, copy formats and lines (`block.rs`).

use super::*;
use jnana_db::Engine;

const PG: Engine = Engine::Postgres;

/// A finished block of yours: `sql`, the transaction at its prompt
/// (`open`), its output tag.
fn blk(id: u64, sql: &str, open: bool, tag: &str) -> Block {
    let mut b = Block::new(id, "shop=>".into(), sql.into());
    b.mark = Mark::Ok;
    b.statements = vec![sql.into()];
    b.lines = vec![Line::out(tag)];
    b.at = Some(BlockAt { user: "u".into(), database: "shop".into(), schema: None, txn: if open { TxnShown::Open { writes: 1, uncounted: false } } else { TxnShown::Idle } });
    b
}

fn ended(mut blocks: Vec<Block>, committed: bool) -> Vec<Block> {
    let end = TxnEnd { committed, at: "17:42".into(), by: Some("you".into()) };
    for b in &mut blocks {
        b.txn_end = Some(end.clone());
    }
    blocks
}

/// The bar's Commit: highlighted (yours), its comment in the copy.
#[test]
fn a_joined_commit_copies_with_its_comment() {
    let mut blocks = ended(vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "commit;", true, "COMMIT")], true);
    join_txn_end(&mut blocks, 1, "your Commit · 16:12:40", PG).expect("joined");
    let b = &blocks[0];
    let n = b.line_note(1, "commit;").expect("noted");
    assert_eq!((n.by, n.faded()), (LineBy::User, false));
    assert!(b.line_note(0, "update t set a = 1 where id = 1;").is_none());
    assert_eq!(b.copy(CopyPart::Statement), "update t set a = 1 where id = 1;\ncommit;  -- your Commit · 16:12:40");
    assert!(b.copy(CopyPart::Both(CopyFormat::Text)).starts_with("update t set a = 1 where id = 1;\ncommit;  -- your Commit · 16:12:40\n\n"));
}

/// Lines Jnana sent for an agent say what it did, and fade.
#[test]
fn jnanas_lines_for_an_agent_say_what_it_did() {
    let mut b = agent(blk(1, "update t set a = 1 where id = 1;\nCOMMIT;", false, "UPDATE 1"), "Qa19Bot");
    b.agent.as_mut().unwrap().added = vec!["COMMIT;".into()];
    let n = b.line_note(1, "COMMIT;").expect("noted");
    assert_eq!((n.note.as_str(), n.by, n.faded()), ("committed by Jnana", LineBy::Jnana, true));
    assert_eq!(b.copy(CopyPart::Statement), "update t set a = 1 where id = 1;\nCOMMIT;  -- committed by Jnana");
    // Under the agent's Autocommit: the reason and when.
    b.finished = Some(chrono::Local::now());
    let at = b.finished.unwrap().format("%H:%M:%S").to_string();
    b.agent.as_mut().unwrap().autocommit = Some(true);
    assert_eq!(b.line_note(1, "COMMIT;").unwrap().note, format!("committed by Jnana · Autocommit · {at}"));
    assert_eq!(b.copy(CopyPart::Statement), format!("update t set a = 1 where id = 1;\nCOMMIT;  -- committed by Jnana · Autocommit · {at}"));
    assert_eq!(autocommit_end_by("Qa19Bot"), "Jnana, on Qa19Bot's Autocommit");
    assert!(!b.agent.as_ref().unwrap().manual_commit());

    let mut dry = agent(blk(2, "BEGIN;\ndelete from t where id = 2;\nROLLBACK;", false, "DELETE 1"), "Qa19Bot");
    dry.agent.as_mut().unwrap().dry_run = true;
    assert_eq!(dry.input_with_notes(), "BEGIN;  -- dry run by Jnana\ndelete from t where id = 2;\nROLLBACK;  -- rolled back by Jnana");
    assert!(dry.line_note(1, "delete from t where id = 2;").is_none(), "the agent's own statement has no comment");
    assert_eq!(jnana_line_note("SELECT * FROM t WHERE id = 2;", true), "dry run by Jnana");
    assert_eq!(jnana_line_note("ROLLBACK TO SAVEPOINT jnana_dry;", true), "rolled back by Jnana");
}

/// Phase 19: with its Autocommit off, the agent's write left its own
/// transaction open; its COMMIT joins the write as one block, highlighted
/// ("sent by"), and no Jnana COMMIT is in it.
#[test]
fn a_manual_commit_agents_commit_joins_its_write() {
    let mut write = agent(blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), "Qa19Bot");
    write.agent.as_mut().unwrap().autocommit = Some(false);
    let mut commit = agent(blk(2, "COMMIT;", true, "COMMIT"), "Qa19Bot");
    commit.agent.as_mut().unwrap().autocommit = Some(false);
    let mut blocks = ended(vec![write, commit], true);
    assert_eq!(join_txn_end(&mut blocks, 1, "sent by Qa19Bot · 16:31:00", PG), Some((1, vec![2])));
    let b = &blocks[0];
    let n = b.line_note(1, "COMMIT;").expect("noted");
    assert_eq!((n.by, n.faded()), (LineBy::Agent, false));
    assert_eq!(b.copy(CopyPart::Statement), "update t set a = 1 where id = 1;\nCOMMIT;  -- sent by Qa19Bot · 16:31:00");
    assert!(b.agent.as_ref().unwrap().manual_commit());
    assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed));
}

/// A folded block's id still finds a block: the one it was folded into.
#[test]
fn a_folded_id_finds_the_block_it_joined() {
    let mut blocks = ended(vec![blk(1, "select 1;", false, "1 row"), blk(2, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(3, "COMMIT;", true, "COMMIT")], true);
    assert_eq!(join_txn_end(&mut blocks, 2, "your Commit · 17:42:05", PG), Some((2, vec![3])));
    assert_eq!(find_block(&blocks, 1), Some(0));
    assert_eq!(find_block(&blocks, 2), Some(1));
    assert_eq!(find_block(&blocks, 3), Some(1), "the folded COMMIT resolves to the write's block");
    assert_eq!(find_block(&blocks, 4), None);
}

/// Autocommit unticked: the write, then the bar's Commit: one block.
#[test]
fn the_bars_commit_joins_the_one_write() {
    let mut blocks = ended(vec![blk(1, "update t set a = a + 1 where id = 1;", false, "UPDATE 1"), blk(2, "COMMIT;", true, "COMMIT")], true);
    assert_eq!(join_txn_end(&mut blocks, 1, "your Commit · 17:42:05", PG), Some((1, vec![2])));
    assert_eq!(blocks.len(), 1);
    let b = &blocks[0];
    assert_eq!(b.input, "update t set a = a + 1 where id = 1;\nCOMMIT;");
    assert_eq!(b.statements.len(), 2, "the COMMIT is one of its statements");
    assert_eq!(b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["UPDATE 1", "COMMIT"]);
    assert_eq!(b.joined_line("COMMIT;").map(|j| j.note.as_str()), Some("your Commit · 17:42:05"));
    assert!(b.joined_line("update t set a = a + 1 where id = 1;").is_none());
    assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed));
    assert!(!fades(b, txn_state(b, true, TxnShown::Idle).1), "committed: never faded");
}

/// Live check: the waiting bar's Roll back ends the one write as one
/// block, `ROLLBACK;  -- your Roll back · time`, highlighted (yours).
#[test]
fn the_bars_roll_back_joins_the_one_write() {
    let mut blocks = ended(vec![blk(1, "update t set a = 4 where id = 4;", false, "UPDATE 1"), blk(2, "ROLLBACK;", true, "ROLLBACK")], false);
    assert_eq!(join_txn_end(&mut blocks, 1, "your Roll back · 19:05:58", PG), Some((1, vec![2])));
    assert_eq!(blocks.len(), 1);
    let b = &blocks[0];
    assert_eq!(b.copy(CopyPart::Statement), "update t set a = 4 where id = 4;\nROLLBACK;  -- your Roll back · 19:05:58");
    assert!(b.line_note(1, "ROLLBACK;").is_some_and(|n| n.by == LineBy::User && !n.faded()));
    assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::RolledBack));
}

/// A typed ROLLBACK joins too, and the block reads Rolled back, faded.
#[test]
fn a_typed_rollback_joins_and_fades() {
    let mut blocks = ended(vec![blk(4, "delete from t where id = 9;", false, "DELETE 1"), blk(5, "rollback;", true, "ROLLBACK")], false);
    assert_eq!(join_txn_end(&mut blocks, 1, "typed by you · 17:43:00", PG), Some((4, vec![5])));
    let b = &blocks[0];
    assert_eq!(b.joined[0].note, "typed by you · 17:43:00");
    assert_eq!(b.joined[0].by, LineBy::User);
    assert_eq!(b.input_with_notes(), "delete from t where id = 9;\nrollback;  -- typed by you · 17:43:00");
    let (state, bar) = txn_state(b, b.writes(PG), TxnShown::Idle);
    assert_eq!((state, bar), (Some(TxnState::RolledBack), Some(WriteBar::RolledBack)));
    assert!(fades(b, bar));
}

/// Autocommit ticked: a typed BEGIN, one write, its end: one block.
#[test]
fn begin_write_commit_join_as_one_block() {
    let mut begin = blk(7, "begin;", false, "BEGIN");
    begin.finished = Some(chrono::Local::now());
    let mut blocks = ended(vec![blk(6, "select 1;", false, "1 row"), begin, blk(8, "update t set a = 2 where id = 1;", true, "UPDATE 1"), blk(9, "commit;", true, "COMMIT")], true);
    blocks[0].txn_end = None;
    assert_eq!(join_txn_end(&mut blocks, 3, "your Commit · 17:44:00", PG), Some((8, vec![9, 7])));
    assert_eq!(blocks.iter().map(|b| b.id).collect::<Vec<_>>(), [6, 8]);
    let b = &blocks[1];
    assert_eq!(b.input, "begin;\nupdate t set a = 2 where id = 1;\ncommit;");
    assert_eq!(b.statements, ["begin;", "update t set a = 2 where id = 1;", "commit;"]);
    assert_eq!(b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["BEGIN", "UPDATE 1", "COMMIT"]);
    assert!(b.joined[0].note.starts_with("typed by you · "), "{}", b.joined[0].note);
    assert_eq!(b.joined[1].sql, "commit;");
    assert!(b.at.as_ref().is_some_and(|a| a.txn.is_idle()), "it opened at the BEGIN's prompt");
    assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed));
}

/// TX4: Jnana's own rollback after one write joins as a muted line,
/// never one of the statements the user sent.
#[test]
fn jnanas_auto_rollback_joins_the_one_write() {
    let mut blocks = ended(vec![blk(3, "update t set a = 3 where id = 1;", false, "UPDATE 1")], false);
    let note = "rolled back by Jnana · left open 5 minutes · 17:47:00";
    assert_eq!(join_jnana_rollback(&mut blocks, note, vec![Line::out("ROLLBACK")], PG), Some((3, None)));
    let b = &blocks[0];
    assert_eq!(b.input, "update t set a = 3 where id = 1;\nROLLBACK;");
    // QA Run 3, B9: the output says UPDATE 1, then ROLLBACK.
    assert_eq!(b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["UPDATE 1", "ROLLBACK"]);
    assert_eq!(b.statements.len(), 1, "the user didn't send it");
    assert!(b.joined_line("ROLLBACK;").is_some_and(|j| j.by == LineBy::Jnana && j.note == note));
    assert!(b.line_note(1, "ROLLBACK;").is_some_and(|n| n.faded()), "Jnana's own: faded");
    assert_eq!(b.copy(CopyPart::Statement), "update t set a = 3 where id = 1;\nROLLBACK;  -- rolled back by Jnana · left open 5 minutes · 17:47:00");
    assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::RolledBack));
    // With a typed BEGIN before it, that joins too.
    let mut blocks = ended(vec![blk(1, "begin;", false, "BEGIN"), blk(2, "update t set a = 3 where id = 1;", true, "UPDATE 1")], false);
    assert_eq!(join_jnana_rollback(&mut blocks, note, vec![Line::out("ROLLBACK")], PG), Some((2, Some(1))));
    assert_eq!(blocks[0].input, "begin;\nupdate t set a = 3 where id = 1;\nROLLBACK;");
}

/// QA P20-9 (the user's rule): a COMMIT or ROLLBACK that directly
/// follows the transaction's last write joins that write's block,
/// however many writes came before it; the earlier writes and a BEGIN
/// stay their own blocks.
#[test]
fn an_end_joins_the_last_write_whatever_came_before() {
    let mut two = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "update t set a = 2 where id = 2;", true, "UPDATE 1"), blk(3, "commit;", true, "COMMIT")];
    assert_eq!(join_txn_end(&mut two, 2, "your Commit · 23:27:51", PG), Some((2, vec![3])));
    assert_eq!(two.len(), 2, "the first write keeps its block");
    assert_eq!(two[1].input, "update t set a = 2 where id = 2;\ncommit;");
    let mut begun = vec![blk(1, "begin;", false, "BEGIN"), blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), blk(3, "update t set a = 2 where id = 2;", true, "UPDATE 1"), blk(4, "rollback;", true, "ROLLBACK")];
    assert_eq!(join_txn_end(&mut begun, 3, "your Roll back · 23:28:00", PG), Some((3, vec![4])));
    assert_eq!(begun.len(), 3, "the BEGIN stays with the first write's place");
    assert!(begun[2].joined_line("rollback;").is_some());
}

/// Anything else stays as separate blocks: a read or nothing between.
#[test]
fn an_end_after_anything_but_a_write_never_joins() {
    let cases: Vec<(&str, Vec<Block>)> = vec![
        ("a read in between", vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "select * from t;", true, "1 row"), blk(3, "commit;", true, "COMMIT")]),
        ("BEGIN with nothing", vec![blk(1, "begin;", false, "BEGIN"), blk(2, "commit;", true, "COMMIT")]),
        ("a read after two writes", vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "update t set a = 2 where id = 2;", true, "UPDATE 1"), blk(3, "select 1;", true, "1 row"), blk(4, "commit;", true, "COMMIT")]),
    ];
    for (why, mut blocks) in cases {
        let before = blocks.clone();
        let end = blocks.len() - 1;
        assert_eq!(join_txn_end(&mut blocks, end, "typed", PG), None, "{why}");
        assert_eq!(blocks, before, "{why}: nothing changed");
    }
    // A failed write.
    let mut failed = vec![blk(1, "update t set a = 'x' where id = 1;", false, "ERROR"), blk(2, "rollback;", true, "ROLLBACK")];
    failed[0].mark = Mark::Error;
    assert_eq!(join_txn_end(&mut failed, 1, "typed", PG), None, "a failure");
    // An agent's write.
    let mut agent = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "commit;", true, "COMMIT")];
    agent[0].run_by = RunBy::Agent;
    assert_eq!(join_txn_end(&mut agent, 1, "typed", PG), None, "an agent's block");
    // The end isn't a COMMIT or ROLLBACK (a savepoint's rollback).
    let mut to = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "rollback to savepoint a;", true, "ROLLBACK")];
    assert_eq!(join_txn_end(&mut to, 1, "typed", PG), None);
    // Autocommit ticked, no BEGIN: the write committed by itself.
    let mut idle = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "commit;", false, "WARNING")];
    assert_eq!(join_txn_end(&mut idle, 1, "typed", PG), None, "no transaction was open at the COMMIT");
    // Jnana's rollback after two writes stays apart.
    let mut two = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "update t set a = 2 where id = 2;", true, "UPDATE 1")];
    assert_eq!(join_jnana_rollback(&mut two, "by Jnana", Vec::new(), PG), None);
}

/// `blk`, sent by agent `name`.
fn agent(mut b: Block, name: &str) -> Block {
    b.run_by = RunBy::Agent;
    b.agent = Some(BlockAgent {
        name: "Claude Code".into(),
        reason: "r".into(),
        step: None,
        from_history: false,
        dry_run: false,
        approved: None,
        added: Vec::new(),
        always_allowed: None,
        sent_by: None,
        code_run: None,
        display: Some(name.into()),
        autocommit: None,
    });
    b
}

/// Canvas P14: the agent's BEGIN, one write, then its own COMMIT in a
/// later run: one agent block, Committed (never Autocommitted), and a
/// reader after the COMMIT's old number still finds it.
#[test]
fn an_agents_begin_write_commit_join_as_one_block() {
    let mut blocks = ended(
        vec![
            agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"),
            agent(blk(2, "update jnana_tt set amount = amount + 1 where id = 2;", true, "UPDATE 1"), "Qa19Bot"),
            agent(blk(3, "commit;", true, "COMMIT"), "Qa19Bot"),
        ],
        true,
    );
    for b in &mut blocks {
        b.txn_end.as_mut().unwrap().by = Some("Qa19Bot".into());
    }
    assert_eq!(join_txn_end(&mut blocks, 2, "sent by Qa19Bot · 17:50:00", PG), Some((2, vec![3, 1])));
    assert_eq!(blocks.len(), 1);
    let b = &blocks[0];
    assert_eq!(b.run_by, RunBy::Agent);
    assert_eq!(b.input, "begin;\nupdate jnana_tt set amount = amount + 1 where id = 2;\ncommit;");
    assert!(b.joined[0].note.starts_with("sent by Qa19Bot"), "{}", b.joined[0].note);
    assert_eq!(b.joined[1].note, "sent by Qa19Bot · 17:50:00");
    assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed), "its own transaction: Committed");
    assert!(b.since(2), "the COMMIT's run (after block 2) answers with this block");
    assert!(!b.since(3));
    // BEGIN sent with the write in one input, then the COMMIT.
    let mut blocks = vec![
        agent(blk(4, "begin;\nupdate t set a = 1 where id = 1;", false, "BEGIN\nUPDATE 1"), "Qa19Bot"),
        agent(blk(5, "commit;", true, "COMMIT"), "Qa19Bot"),
    ];
    blocks[0].statements = vec!["begin;".into(), "update t set a = 1 where id = 1;".into()];
    assert_eq!(join_txn_end(&mut blocks, 1, "sent by Qa19Bot · 17:51:00", PG), Some((4, vec![5])));
    assert_eq!(blocks[0].joined.iter().map(|j| j.sql.as_str()).collect::<Vec<_>>(), ["begin;", "commit;"]);
    // Before its COMMIT, its write is Uncommitted.
    let open = agent(blk(6, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot");
    assert_eq!(txn_state(&open, true, TxnShown::Open { writes: 1, uncounted: false }).0, Some(TxnState::Uncommitted));
}

/// The agent's own ROLLBACK joins too, faded.
#[test]
fn an_agents_begin_write_rollback_join_and_fade() {
    let mut blocks = ended(
        vec![
            agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"),
            agent(blk(2, "delete from t where id = 9;", true, "DELETE 1"), "Qa19Bot"),
            agent(blk(3, "rollback;", true, "ROLLBACK"), "Qa19Bot"),
        ],
        false,
    );
    assert_eq!(join_txn_end(&mut blocks, 2, "sent by Qa19Bot · 17:52:00", PG), Some((2, vec![3, 1])));
    let (state, bar) = txn_state(&blocks[0], true, TxnShown::Idle);
    assert_eq!(state, Some(TxnState::RolledBack));
    assert!(fades(&blocks[0], bar));
}

/// An agent's end joins its own last write (P20-9: whatever came
/// before); your block in between, or your end of its transaction, or a
/// dry run: separate blocks.
#[test]
fn an_agents_end_joins_only_its_own_last_write() {
    let mut two = vec![
        agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"),
        agent(blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot"),
        agent(blk(3, "update t set a = 2 where id = 2;", true, "UPDATE 1"), "Qa19Bot"),
        agent(blk(4, "commit;", true, "COMMIT"), "Qa19Bot"),
    ];
    assert_eq!(join_txn_end(&mut two, 3, "x", PG), Some((3, vec![4])), "two writes: the last one");
    let mut yours_between = vec![agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"), blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), agent(blk(3, "commit;", true, "COMMIT"), "Qa19Bot")];
    assert_eq!(join_txn_end(&mut yours_between, 2, "x", PG), None, "your write in its transaction");
    let mut you_end = vec![agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"), agent(blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot"), blk(3, "commit;", true, "COMMIT")];
    assert_eq!(join_txn_end(&mut you_end, 2, "x", PG), None, "you ended the agent's transaction");
    let mut dry = vec![agent(blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), "Qa19Bot"), agent(blk(2, "rollback;", true, "ROLLBACK"), "Qa19Bot")];
    dry[0].agent.as_mut().unwrap().dry_run = true;
    assert_eq!(join_txn_end(&mut dry, 1, "x", PG), None, "a dry run");
}

/// QA build 5 (c136): the COMMIT Jnana added after an agent's write,
/// alone on its block because a read sat between, is Autocommitted
/// (never Committed) and is Jnana's commit; the agent's own `commit;`
/// stays Committed.
#[test]
fn jnanas_lone_commit_block_is_autocommitted() {
    let mut jnana = agent(blk(3, "COMMIT;", true, "COMMIT"), "Qa20Bot");
    jnana.agent.as_mut().unwrap().added = vec!["COMMIT;".into()];
    jnana.txn_end = Some(TxnEnd { committed: true, at: "23:16".into(), by: Some(autocommit_end_by("Qa20Bot")) });
    assert!(jnana.jnanas_commit());
    assert_eq!(txn_state(&jnana, false, TxnShown::Idle).0, Some(TxnState::Autocommitted));
    let mut own = agent(blk(4, "commit;", true, "COMMIT"), "Qa20Bot");
    own.txn_end = Some(TxnEnd { committed: true, at: "23:17".into(), by: Some("Qa20Bot".into()) });
    assert!(!own.jnanas_commit(), "the agent sent it");
    assert_eq!(txn_state(&own, false, TxnShown::Idle).0, Some(TxnState::Committed));
}

/// TX4 for an agent: Jnana's automatic rollback after its one write.
#[test]
fn jnanas_auto_rollback_joins_an_agents_one_write() {
    let mut blocks = ended(vec![agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"), agent(blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot")], false);
    assert_eq!(join_jnana_rollback(&mut blocks, "rolled back by Jnana · left open 5 minutes · 17:57:00", vec![Line::out("ROLLBACK")], PG), Some((2, Some(1))));
    let b = &blocks[0];
    assert_eq!(b.input, "begin;\nupdate t set a = 1 where id = 1;\nROLLBACK;");
    // QA Run 3, B9: its result follows the write's, as a typed end's.
    let out: Vec<&str> = b.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(out.last(), Some(&"ROLLBACK"), "{out:?}");
    assert!(out.contains(&"UPDATE 1"), "{out:?}");
    assert!(b.joined[0].note.starts_with("sent by Qa19Bot"));
    assert_eq!(b.joined[0].by, LineBy::Agent);
    assert!(!b.line_note(0, "begin;").unwrap().faded(), "the agent's own BEGIN: highlighted");
    assert_eq!(b.joined[1].by, LineBy::Jnana);
    assert_eq!(txn_state(b, true, TxnShown::Idle).0, Some(TxnState::RolledBack));
}

/// Canvas P11: every block of a rolled-back transaction fades; a
/// committed one never does.
#[test]
fn a_rolled_back_transaction_fades_every_block() {
    let rolled = ended(vec![blk(1, "begin;", false, "BEGIN"), blk(2, "select 1;", true, "1 row"), blk(3, "update t set a = 1 where id = 1;", true, "UPDATE 1"), blk(4, "rollback;", true, "ROLLBACK")], false);
    for b in &rolled {
        let (_, bar) = txn_state(b, b.writes(PG), TxnShown::Idle);
        assert!(fades(b, bar), "{}", b.input);
    }
    let committed = ended(vec![blk(1, "begin;", false, "BEGIN"), blk(2, "select 1;", true, "1 row"), blk(3, "commit;", true, "COMMIT")], true);
    for b in &committed {
        let (_, bar) = txn_state(b, b.writes(PG), TxnShown::Idle);
        assert!(!fades(b, bar), "{}", b.input);
    }
    // Outside any transaction: never.
    let plain = blk(9, "select 1;", false, "1 row");
    assert!(!fades(&plain, None));
}

/// KNOWN GAP, pinned for the later "outcome unknown" phase
/// (docs/PHASE23.md, Deferred); not the intended display. The session
/// is lost while the user's COMMIT runs: the COMMIT may or may not have
/// landed, no TxnEnded reaches the terminal (db publishes no
/// TxnRolledBack for it, phase 23), and the transaction is gone (`now`
/// Idle). Required today: no block reads Committed or Rolled back.
/// Pinned (the gap): the write keeps "○ Uncommitted" for a transaction
/// that no longer exists, and the COMMIT reads Failed. When the later
/// phase lands, replace the pinned half with "Outcome unknown".
#[test]
fn a_commit_lost_mid_flight_is_neither_committed_nor_rolled_back_known_gap() {
    let begin = blk(1, "begin;", false, "BEGIN");
    let write = blk(2, "insert into t values (1);", true, "INSERT 0 1");
    let mut commit = blk(3, "commit;", true, "");
    commit.mark = Mark::Error;
    commit.lines = vec![Line::new(LineKind::Error, "The connection to Shop was lost while the statement ran: it may or may not have run.")];
    let blocks = vec![begin, write, commit];
    let states: Vec<_> = blocks.iter().zip(rails(&blocks, TxnShown::Idle)).map(|(b, (_, after))| txn_state(b, b.writes(PG), after)).collect();
    for (b, (state, bar)) in blocks.iter().zip(&states) {
        assert!(!matches!(state, Some(TxnState::Committed | TxnState::Autocommitted | TxnState::RolledBack)), "{}: {state:?}", b.input);
        assert!(!matches!(bar, Some(WriteBar::RolledBack | WriteBar::Span(SpanTone::RolledBack))), "{}: {bar:?}", b.input);
    }
    // The gap, as it is today (not correct; see above).
    assert_eq!(states[1].0, Some(TxnState::Uncommitted), "the write: {:?}", states);
    assert_eq!(states[2].0, Some(TxnState::Failed), "the COMMIT: {:?}", states);
}
