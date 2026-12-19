//! Headless tests of the transaction line (phase 18 board TransactionLine,
//! TL1–TL14).
//!
//! Not here: the other transaction tests (`join_tests.rs`, `tests.rs`).

use super::*;
use jnana_db::Engine;

const PG: Engine = Engine::Postgres;
const OPEN: TxnShown = TxnShown::Open { writes: 1, uncounted: false };

/// A finished block of yours: `sql`, whether a transaction was open
/// at its prompt.
fn blk(id: u64, sql: &str, open: bool) -> Block {
    let mut b = Block::new(id, "shop=>".into(), sql.into());
    b.mark = Mark::Ok;
    b.statements = vec![sql.into()];
    b.at = Some(BlockAt { user: "u".into(), database: "shop".into(), schema: None, txn: if open { OPEN } else { TxnShown::Idle } });
    b
}

/// Marks `blocks` as one transaction that ended (as the tab does).
fn ended(blocks: &mut [Block], committed: bool, by: &str) {
    for b in blocks {
        b.txn_end = Some(TxnEnd { committed, at: "17:42".into(), by: Some(by.into()) });
    }
}

/// As the tab reads it: each block's state from the transaction after it.
fn lines(blocks: &[Block], now: TxnShown) -> TxnLines {
    let at = |j: usize| blocks.get(j).map_or(now, |b| b.at.as_ref().map_or(TxnShown::Idle, |a| a.txn));
    let states: Vec<_> = blocks.iter().enumerate().map(|(i, b)| txn_state(b, b.writes(PG), at(i + 1))).collect();
    txn_lines(blocks, &states, now, PG)
}

fn seg(l: &TxnLines, i: usize) -> &TxnSeg {
    l.segs[i].as_ref().unwrap_or_else(|| panic!("block {i} has a piece: {:?}", l.segs))
}

#[test]
fn one_span_runs_unbroken_through_a_read() {
    let mut b = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "select * from t;", true), blk(4, "update t set a = 2;", true), blk(5, "commit;", true)];
    ended(&mut b, true, "you");
    let l = lines(&b, TxnShown::Idle);
    assert!(l.segs.iter().all(Option::is_some), "every block carries the line: {:?}", l.segs);
    assert!(l.segs.iter().flatten().all(|s| s.span == 0 && s.txn == Some(1) && s.tone == LineTone::Saved));
    let flags: Vec<_> = l.segs.iter().flatten().map(|s| (s.start, s.end, s.write)).collect();
    assert_eq!(flags, [(true, false, false), (false, false, true), (false, false, false), (false, false, true), (false, true, false)]);
    // TL14.
    let labels: Vec<_> = l.segs.iter().flatten().map(|s| s.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Starts transaction 1",
            "Write 1 of 2 in transaction 1, committed",
            "Read in transaction 1, committed",
            "Write 2 of 2 in transaction 1, committed",
            "Ends transaction 1, committed, 2 writes"
        ]
    );
    assert!(!l.segs.iter().flatten().any(|s| s.open), "solid once it ended");
    assert_eq!(l.open, None, "no tail");
}

#[test]
fn an_open_span_has_a_ring_no_end_and_runs_into_the_prompt() {
    let b = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "select 1;", true)];
    let l = lines(&b, OPEN);
    assert!(l.segs.iter().flatten().all(|s| s.open && s.tone == LineTone::Open));
    assert!(seg(&l, 0).start && !seg(&l, 2).end, "a start ring, no end dot");
    assert_eq!(l.open, Some((1, LineTone::Open)), "the prompt's tail");
    assert_eq!(seg(&l, 1).label, "Write 1 of 1 in transaction 1, uncommitted");
    assert_eq!(seg(&l, 2).label, "Read in transaction 1, open");
    // Aborted (PostgreSQL): red, still running into the prompt.
    let l = lines(&b, TxnShown::Failed);
    assert_eq!(l.open, Some((1, LineTone::Failed)));
}

#[test]
fn every_state_has_its_tone() {
    // Autocommitted (yours, or an agent's under Always allow): its own
    // one-block span, ochre.
    let l = lines(&[blk(1, "update t set a = 1;", false)], TxnShown::Idle);
    let s = seg(&l, 0);
    assert_eq!((s.tone, s.write, s.start, s.end, s.txn, s.label.as_str()), (LineTone::Saved, true, true, true, None, "Write, autocommitted"));
    let mut allowed = blk(1, "update t set a = 1;\nCOMMIT;", false);
    allowed.run_by = RunBy::Agent;
    ended(std::slice::from_mut(&mut allowed), true, "Jnana, under Always allow commits for Claude Code");
    let l = lines(&[allowed], TxnShown::Idle);
    assert_eq!((seg(&l, 0).tone, seg(&l, 0).write), (LineTone::Saved, true), "always allowed: ochre");
    // Rolled back: rose.
    let mut b = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "rollback;", true)];
    ended(&mut b, false, "you");
    let l = lines(&b, TxnShown::Idle);
    assert!(l.segs.iter().flatten().all(|s| s.tone == LineTone::RolledBack));
    assert_eq!(seg(&l, 2).label, "Ends transaction 1, rolled back, 1 write");
    // A write that failed by itself: red, its own span.
    let mut failed = blk(1, "update t set a = 1/0;", false);
    failed.mark = Mark::Error;
    let l = lines(&[failed], TxnShown::Idle);
    assert_eq!((seg(&l, 0).tone, seg(&l, 0).label.as_str()), (LineTone::Failed, "Write, failed"));
    // Reads outside a transaction have no line.
    assert_eq!(lines(&[blk(1, "select 1;", false)], TxnShown::Idle).segs, [None]);
}

#[test]
fn two_transactions_in_a_row_are_two_spans() {
    let mut a = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "commit;", true)];
    ended(&mut a, true, "you");
    let mut b = vec![blk(4, "begin;", false), blk(5, "delete from t where a = 1;", true), blk(6, "commit;", true)];
    ended(&mut b, true, "you");
    a.extend(b);
    a.push(blk(7, "update t set a = 3;", false));
    let l = lines(&a, TxnShown::Idle);
    assert!(seg(&l, 2).end && seg(&l, 3).start, "an end dot, then the next start dot");
    assert_ne!(seg(&l, 2).span, seg(&l, 3).span);
    assert_eq!((seg(&l, 3).txn, seg(&l, 5).label.as_str()), (Some(2), "Ends transaction 2, committed, 1 write"));
    assert_eq!((seg(&l, 6).txn, seg(&l, 6).start, seg(&l, 6).end), (None, true, true), "then an autocommitted write by itself");
}
