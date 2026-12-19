//! A transaction as its blocks show it: the span and rails, each block's
//! margin state and write bar, the transaction line, and the joining of a
//! one-write transaction's BEGIN and end into its write's block.
//!
//! Not here: the block model, lines and copy formats (`block.rs`), who ran a
//! block and its agent facts (`block.rs`), the live transaction's run
//! bookkeeping (`tab.rs`), drawing (`tab/view.rs`).

use super::*;

/// The blocks of the transaction that just ended, by index: from the last
/// block back to the one that opened it (the first whose prompt had no
/// transaction), skipping none in between. Empty when the last block's
/// prompt and every one before it show no transaction and it isn't one
/// (nothing to mark).
pub fn txn_span(blocks: &[Block]) -> std::ops::Range<usize> {
    let open = |b: &Block| b.at.as_ref().is_some_and(|a| !a.txn.is_idle());
    let Some(last) = blocks.len().checked_sub(1) else { return 0..0 };
    let mut start = last;
    while open(&blocks[start]) && start > 0 && blocks[start - 1].txn_end.is_none() {
        start -= 1;
        if !open(&blocks[start]) {
            break;
        }
    }
    start..blocks.len()
}

/// The gutter's transaction rail of each block: the transaction at its
/// prompt (the rail above its first line's middle) and after it (below):
/// the next block's, the terminal's `now` for the last one. A rail runs
/// from the statement that opened a transaction to the one that ended it.
pub fn rails(blocks: &[Block], now: TxnShown) -> Vec<(TxnShown, TxnShown)> {
    let at = |b: &Block| b.at.as_ref().map_or(TxnShown::Idle, |a| a.txn);
    blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (at(b), blocks.get(i + 1).map_or(now, at)))
        .collect()
}

/// The transaction state a finished block's margin says (phase 19, board
/// "Query statuses"). Running, waiting, refused, cancelled and not run come
/// from the block's [`Mark`] instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnState {
    /// ○ A write inside the open transaction (ochre).
    Uncommitted,
    /// ✓ A write whose transaction committed.
    Committed,
    /// ✓ It committed by itself: outside a transaction, or an agent's write
    /// on Allow (its own transaction).
    Autocommitted,
    /// ↺ Its transaction rolled back, or it was a dry run (rose).
    RolledBack,
    /// × It failed.
    Failed,
    /// × A write before the statement that failed its transaction
    /// (PostgreSQL): it can't be committed now.
    CantCommit,
    /// ○ A read inside the open transaction: it sees the uncommitted writes.
    InTransaction,
}

impl TxnState {
    /// The margin's words.
    pub fn words(self) -> &'static str {
        match self {
            TxnState::Uncommitted => "Uncommitted",
            TxnState::Committed => "Committed",
            TxnState::Autocommitted => "Autocommitted",
            TxnState::RolledBack => "Rolled back",
            TxnState::Failed => "Failed",
            TxnState::CantCommit => "Can\u{2019}t commit",
            TxnState::InTransaction => "In transaction",
        }
    }

    /// Its glyph: ○, ✓, ↺ or ×.
    pub fn glyph(self) -> &'static str {
        match self {
            TxnState::Uncommitted | TxnState::InTransaction => "○",
            TxnState::Committed | TxnState::Autocommitted => "✓",
            TxnState::RolledBack => "↺",
            TxnState::Failed | TxnState::CantCommit => "×",
        }
    }
}

/// The write's side bar at the margin's edge (phase 19): every write keeps
/// one, for good; reads have none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteBar {
    /// Ochre: it wrote (open, committed or autocommitted).
    Wrote,
    /// Rose: its transaction rolled back (the body is drawn at 0.6).
    RolledBack,
    /// Red: it failed and changed nothing, or can't be committed.
    Failed,
    /// Live QA (13 Dec, the user's call): not a write, but inside a
    /// transaction (its BEGIN, a read in it, the COMMIT or ROLLBACK that
    /// ended it): the bar runs on through it in the transaction's tone, so
    /// the transaction reads as one bracket. Never greyed.
    Span(SpanTone),
}

/// The tone of a [`WriteBar::Span`]: the transaction's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanTone {
    /// Open, or committed: ochre, as its writes.
    Wrote,
    /// Rolled back: rose.
    RolledBack,
    /// Aborted by an error: red.
    Failed,
}

/// What a finished block's margin says, and its side bar: `writes`, whether
/// one of its statements writes; `after`, the transaction just after it
/// ([`rails`]' second value). `None` for a state its [`Mark`] tells
/// (running, refused…), a client command that sent nothing, and a read whose
/// transaction has ended (its In transaction line goes).
pub fn txn_state(b: &Block, writes: bool, after: TxnShown) -> (Option<TxnState>, Option<WriteBar>) {
    let bar = |s: TxnState| match s {
        _ if !writes => None,
        TxnState::RolledBack => Some(WriteBar::RolledBack),
        TxnState::Failed | TxnState::CantCommit => Some(WriteBar::Failed),
        _ => Some(WriteBar::Wrote),
    };
    let state = match b.mark {
        Mark::Error => Some(TxnState::Failed),
        Mark::Ok if b.agent.as_ref().is_some_and(|a| a.dry_run) => Some(TxnState::RolledBack),
        Mark::Ok if b.statements.is_empty() => None,
        Mark::Ok => match &b.txn_end {
            Some(end) if !writes => {
                // A read's line goes with its transaction; the statement
                // that ended it says how.
                // Jnana's own COMMIT on its own block is Autocommitted, as
                // when it joins the write's block.
                let ends = b.statements.iter().any(|s| is_txn_end(s));
                ends.then_some(match end.committed {
                    true if b.jnanas_commit() => TxnState::Autocommitted,
                    true => TxnState::Committed,
                    false => TxnState::RolledBack,
                })
            }
            // An agent's write committed by Autocommit (Jnana's COMMIT on
            // Allow or on the agent's Autocommit) is Autocommitted. A COMMIT
            // someone sent is Committed: yours (live QA, 13 Dec: an older
            // agent write in your transaction), or the agent's own (QA Run 3,
            // C10/D6: with its Autocommit off it wrote, then sent `commit;`).
            // Never inside a transaction the agent began itself (canvas P14).
            Some(end) if end.committed && b.run_by == RunBy::Agent && committed_by_jnana(end) && !in_begun_txn(b) => Some(TxnState::Autocommitted),
            Some(end) if end.committed => Some(TxnState::Committed),
            Some(_) => Some(TxnState::RolledBack),
            None => match after {
                TxnShown::Open { .. } if writes => Some(TxnState::Uncommitted),
                TxnShown::Failed if writes => Some(TxnState::CantCommit),
                TxnShown::Open { .. } | TxnShown::Failed => Some(TxnState::InTransaction),
                TxnShown::Idle => Some(TxnState::Autocommitted),
            },
        },
        Mark::Running | Mark::Refused | Mark::Cancelled => None,
    };
    let span = if writes || b.agent.as_ref().is_some_and(|a| a.dry_run) || !matches!(b.mark, Mark::Ok | Mark::Error) || b.statements.is_empty() {
        None
    } else {
        match (&b.txn_end, after) {
            (Some(end), _) => Some(WriteBar::Span(if end.committed { SpanTone::Wrote } else { SpanTone::RolledBack })),
            (None, TxnShown::Open { .. }) => Some(WriteBar::Span(SpanTone::Wrote)),
            (None, TxnShown::Failed) => Some(WriteBar::Span(SpanTone::Failed)),
            (None, TxnShown::Idle) => None,
        }
    };
    (state, state.and_then(bar).or(span))
}

/// The index of block `id` in `blocks`: the block with that id, else the
/// one it was folded into (canvas P12–P14: a joined BEGIN or end keeps
/// resolving, for Activity's links, annotate, show_as…).
pub fn find_block(blocks: &[Block], id: u64) -> Option<usize> {
    blocks.iter().position(|b| b.id == id).or_else(|| blocks.iter().position(|b| b.folded.contains(&id)))
}

/// Whether Jnana sent the COMMIT that ended the transaction ("Jnana", "Jnana,
/// on Qa19Bot's Autocommit", "Jnana, for Qa19Bot", "Jnana, under Always
/// allow …"): Autocommit's, not a COMMIT the user or the agent sent.
fn committed_by_jnana(end: &TxnEnd) -> bool {
    end.by.as_deref().is_some_and(|by| by == "Jnana" || by.starts_with("Jnana,") || by.starts_with("Jnana "))
}

/// Whether block `b` ran inside a transaction begun on purpose: one was
/// open at its prompt, or it holds the BEGIN itself (sent with it, or
/// joined to it).
fn in_begun_txn(b: &Block) -> bool {
    b.at.as_ref().is_some_and(|a| !a.txn.is_idle()) || b.statements.iter().any(|s| begins_txn(s.trim(), jnana_db::Engine::Postgres))
}

/// The transaction line's tone (phase 18 board TransactionLine, TL1–TL14):
/// ochre wherever it wrote, open or committed, however it was allowed; red
/// when it can't commit or failed; rose once rolled back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTone {
    /// Open: ochre, its start dot a hollow ring.
    Open,
    /// Committed or autocommitted: ochre, solid dots.
    Saved,
    /// Can't commit, or a write failed: red.
    Failed,
    /// Rolled back (or a dry run): rose at 70 %.
    RolledBack,
}

/// One block's piece of its transaction's line (TL1–TL14): the line runs
/// unbroken from the block that opened the transaction to the one that
/// ended it, through reads and cards; 3 px on writes, 1.5 px on the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnSeg {
    pub tone: LineTone,
    /// A write: the thick stretch.
    pub write: bool,
    /// This write failed (red, inside a transaction that still committed).
    pub failed: bool,
    /// The start dot: the transaction's first block.
    pub start: bool,
    /// The end dot: its last block, once it ended.
    pub end: bool,
    /// The transaction is still open: its start dot is a hollow ring and
    /// the line runs on into the prompt.
    pub open: bool,
    /// Its number in the tab ("transaction 1"); `None` for a write that is
    /// its own transaction (autocommitted, a dry run, a failed write).
    pub txn: Option<usize>,
    /// Which span: the index of its first block, unique in the tab.
    pub span: usize,
    /// What it says to assistive tech (TL14).
    pub label: String,
}

/// Every block's piece of the transaction line, and the open
/// transaction's number and tone for the prompt's tail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxnLines {
    pub segs: Vec<Option<TxnSeg>>,
    /// The open transaction's number and tone, when one runs into the prompt.
    pub open: Option<(usize, LineTone)>,
    /// The number the next transaction gets (the prompt's, when the open
    /// one has no block yet).
    pub next: usize,
}

/// The transaction line over `blocks` (TL1–TL14): `states` is each block's
/// [`txn_state`], `now` the transaction at the prompt. A span starts at a
/// block whose prompt had no transaction (BEGIN, the first write, an
/// autocommitted write) and ends at the block after which none is open
/// (COMMIT, ROLLBACK, Jnana's rollback, an autocommitted write by itself).
/// Reads outside a transaction have no line; an agent's note never breaks
/// one.
pub fn txn_lines(blocks: &[Block], states: &[(Option<TxnState>, Option<WriteBar>)], now: TxnShown, engine: jnana_db::Engine) -> TxnLines {
    let at_open = |b: &Block| b.at.as_ref().is_some_and(|a| !a.txn.is_idle());
    let member = |i: usize| !blocks[i].agent_note && (states[i].1.is_some() || at_open(&blocks[i]));
    // Whether a transaction is still open after block `i`.
    let open_after = |i: usize| match (i + 1..blocks.len()).find(|&j| !blocks[j].agent_note) {
        Some(j) => at_open(&blocks[j]),
        None => !now.is_idle(),
    };
    let mut groups: Vec<(Vec<usize>, bool)> = Vec::new();
    let mut current: Option<Vec<usize>> = None;
    for i in 0..blocks.len() {
        if blocks[i].agent_note {
            continue;
        }
        if !member(i) {
            if let Some(g) = current.take() {
                groups.push((g, false));
            }
            continue;
        }
        match current.as_mut() {
            Some(g) if at_open(&blocks[i]) => g.push(i),
            _ => {
                if let Some(g) = current.take() {
                    groups.push((g, false));
                }
                current = Some(vec![i]);
            }
        }
        if !open_after(i) {
            groups.extend(current.take().map(|g| (g, false)));
        }
    }
    groups.extend(current.take().map(|g| (g, true)));

    let mut out = TxnLines { segs: vec![None; blocks.len()], open: None, next: 1 };
    for (g, open) in groups {
        let is_write = |i: usize| blocks[i].writes(engine) && matches!(states[i].1, Some(WriteBar::Wrote | WriteBar::RolledBack | WriteBar::Failed));
        let write_failed = |i: usize| is_write(i) && matches!(states[i].0, Some(TxnState::Failed | TxnState::CantCommit));
        let rolled_back = g.iter().any(|&i| blocks[i].txn_end.as_ref().is_some_and(|e| !e.committed) || matches!(states[i].1, Some(WriteBar::RolledBack | WriteBar::Span(SpanTone::RolledBack))));
        let committed = g.iter().any(|&i| blocks[i].txn_end.as_ref().is_some_and(|e| e.committed));
        let failed = g.iter().any(|&i| write_failed(i) || matches!(states[i].1, Some(WriteBar::Span(SpanTone::Failed)))) || (open && now == TxnShown::Failed);
        let tone = if rolled_back {
            LineTone::RolledBack
        } else if committed {
            LineTone::Saved
        } else if failed {
            LineTone::Failed
        } else if open {
            LineTone::Open
        } else {
            LineTone::Saved
        };
        let begins = |i: usize| blocks[i].statements.iter().any(|s| begins_txn(s.trim(), engine));
        let own = g.len() == 1 && !open && !begins(g[0]);
        let txn = (!own).then(|| {
            out.next += 1;
            out.next - 1
        });
        if open {
            out.open = txn.map(|n| (n, tone));
        }
        let writes = g.iter().filter(|&&i| is_write(i)).count();
        let last = g.len() - 1;
        let mut nth = 0;
        for (k, &i) in g.iter().enumerate() {
            let write = is_write(i);
            nth += usize::from(write);
            let failed = write_failed(i);
            let end = k == last && !open;
            let label = match txn {
                None => match (failed, tone) {
                    (true, _) | (_, LineTone::Failed) => "Write, failed".to_string(),
                    (_, LineTone::RolledBack) => "Write, rolled back".to_string(),
                    _ => "Write, autocommitted".to_string(),
                },
                Some(n) => {
                    let state = match tone {
                        _ if failed => "failed",
                        LineTone::Open => "uncommitted",
                        LineTone::Saved => "committed",
                        LineTone::RolledBack => "rolled back",
                        LineTone::Failed => "can\u{2019}t commit",
                    };
                    let ends = end && blocks[i].statements.iter().any(|s| is_txn_end(s));
                    let count = if writes == 1 { "1 write".to_string() } else { format!("{writes} writes") };
                    if write {
                        format!("Write {nth} of {writes} in transaction {n}, {state}{}", if ends { ", ends it" } else { "" })
                    } else if begins(i) && k == 0 {
                        format!("Starts transaction {n}")
                    } else if end {
                        let how = match tone {
                            LineTone::RolledBack => "rolled back",
                            LineTone::Failed => "failed",
                            _ => "committed",
                        };
                        format!("Ends transaction {n}, {how}, {count}")
                    } else {
                        let state = match tone {
                            LineTone::Open => "open",
                            LineTone::Saved => "committed",
                            LineTone::RolledBack => "rolled back",
                            LineTone::Failed => "failed",
                        };
                        format!("Read in transaction {n}, {state}")
                    }
                }
            };
            out.segs[i] = Some(TxnSeg { tone, write, failed, start: k == 0, end, open, txn, span: g[0], label });
        }
    }
    out
}

/// Canvas P11 (13 Dec): whether a block's body fades because its
/// transaction rolled back. Every block of it (BEGIN, reads, writes, the
/// ROLLBACK itself), so undone data never looks live; `bar` is its side bar
/// from [`txn_state`]. Committed transactions don't fade.
pub fn fades(b: &Block, bar: Option<WriteBar>) -> bool {
    matches!(bar, Some(WriteBar::RolledBack | WriteBar::Span(SpanTone::RolledBack))) || (b.mark == Mark::Ok && b.txn_end.as_ref().is_some_and(|e| !e.committed))
}

/// BEGIN (alone, WORK, TRANSACTION, ISOLATION…) or START TRANSACTION: a
/// statement that opens a transaction on purpose. Never on Oracle, where
/// BEGIN opens a PL/SQL block.
fn begins_txn(statement: &str, engine: jnana_db::Engine) -> bool {
    if engine == jnana_db::Engine::Oracle {
        return false;
    }
    let words: Vec<String> = statement.split_whitespace().take(2).map(|w| w.trim_end_matches(';').to_ascii_uppercase()).collect();
    match (words.first().map(String::as_str), words.get(1).map(String::as_str)) {
        (Some("BEGIN"), None | Some("" | "WORK" | "TRANSACTION" | "ISOLATION" | "READ")) => true,
        (Some("START"), Some("TRANSACTION")) => true,
        _ => false,
    }
}

/// Who a block's one-write transaction belongs to, for joining it (canvas
/// P12–P14): you, or one agent by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    You,
    Agent(String),
}

/// A finished block that can be part of a joined one-write transaction,
/// and whose it is: never a failure, a dry run, a denied or note block,
/// one Jnana added to or sent, the settings sheet's, or one already joined.
fn owner(b: &Block) -> Option<Owner> {
    if b.mark != Mark::Ok || b.from_settings || b.denied || b.agent_note || !b.joined.is_empty() {
        return None;
    }
    match (b.run_by, b.agent.as_ref()) {
        (RunBy::You | RunBy::Assisted, None) => Some(Owner::You),
        (RunBy::Agent, Some(a)) if !a.dry_run && a.added.is_empty() && a.sent_by.is_none() => Some(Owner::Agent(a.shown_name().to_string())),
        _ => None,
    }
}

impl Owner {
    fn line_by(&self) -> LineBy {
        match self {
            Owner::You => LineBy::User,
            Owner::Agent(_) => LineBy::Agent,
        }
    }
}

/// The note after a joined BEGIN: "typed by you · 17:41:58", "sent by
/// Qa19Bot · 17:41:58".
fn begin_note(owner: &Owner, at: Option<chrono::DateTime<chrono::Local>>) -> String {
    let who = match owner {
        Owner::You => "typed by you".to_string(),
        Owner::Agent(name) => format!("sent by {name}"),
    };
    match at {
        Some(t) => format!("{who} · {}", t.format("%H:%M:%S")),
        None => who,
    }
}

/// Canvas P12–P14, TX4: the one-write transaction (yours, or one agent's)
/// that ends right after block index `upto` (exclusive): its write's index,
/// its BEGIN block's when one was sent just before it, and whose it is. The
/// write block holds exactly one write, or a BEGIN and one write sent
/// together. `None` for anything else, which stays as separate blocks: a
/// failure, a read or a second write in between, a BEGIN with no write,
/// someone else's block in between, a write already joined.
///
/// `last_write` (QA P20-9, the user's rule for a COMMIT or ROLLBACK): the
/// transaction may hold earlier writes too; the end joins the block of the
/// last write when it directly follows it, nothing run between, typed in
/// the same entry or the next. Jnana's own rollback (TX4) keeps the
/// one-write rule.
fn one_write_txn(blocks: &[Block], upto: usize, engine: jnana_db::Engine, last_write: bool) -> Option<(Option<usize>, usize, Owner)> {
    let idle_at = |b: &Block| b.at.as_ref().is_some_and(|a| a.txn.is_idle());
    let w = upto.checked_sub(1)?;
    let write = blocks.get(w)?;
    let who = owner(write)?;
    let writes = |s: &String| jnana_db::safety::is_write(s, engine);
    match write.statements.as_slice() {
        // The write opened it (Confirm commits on), or a BEGIN before it.
        [one] if writes(one) => {}
        // A BEGIN and the write sent together (an agent's `begin; update …`).
        [begin, one] if begins_txn(begin.trim(), engine) && writes(one) => return idle_at(write).then_some((None, w, who)),
        _ => return None,
    }
    if idle_at(write) {
        return Some((None, w, who));
    }
    let begin = w.checked_sub(1).and_then(|b| blocks.get(b));
    let one_begin = |begin: &Block| matches!(begin.statements.as_slice(), [s] if begins_txn(s.trim(), engine));
    if let Some(begin) = begin
        && owner(begin).as_ref() == Some(&who)
        && idle_at(begin)
        && one_begin(begin)
    {
        return Some((Some(w - 1), w, who));
    }
    // A later write of an open transaction: its end joins it, with no
    // BEGIN to fold (that sits with the first write).
    last_write.then_some((None, w, who))
}

/// For a write block that holds its own BEGIN (sent with it): that BEGIN's
/// input line, joined muted with `note`.
fn join_inline_begin(write: &mut Block, engine: jnana_db::Engine, who: &Owner) {
    let Some(begin) = write.statements.first().filter(|s| write.statements.len() == 2 && begins_txn(s.trim(), engine)).cloned() else { return };
    // Only when it is a line of its own in the input (its note after it).
    if write.input.lines().any(|l| l.trim() == begin.trim()) {
        let note = begin_note(who, write.finished);
        write.joined.insert(0, JoinedLine { sql: begin.trim().to_string(), note, by: who.line_by() });
    }
}

/// Folds the end of a one-write transaction (the block at `end_ix`, your
/// COMMIT or ROLLBACK, typed or the Commit bar's) into its write's block:
/// its SQL becomes the write's last input line (`note` after it), its
/// statement and output follow the write's, and a BEGIN you typed just
/// before the write joins as its first line ("typed by you · its time"). The
/// write keeps its margin (who, time, run time). Returns the joined
/// block's id and the ids of the blocks folded into it; `None` (nothing
/// changed) when it isn't such a transaction.
pub fn join_txn_end(blocks: &mut Vec<Block>, end_ix: usize, note: &str, engine: jnana_db::Engine) -> Option<(u64, Vec<u64>)> {
    let end = blocks.get(end_ix)?;
    let open_at = end.at.as_ref().is_some_and(|a| !a.txn.is_idle());
    if !open_at || end.statements.len() != 1 || !is_txn_end(&end.statements[0]) {
        return None;
    }
    let end_owner = owner(end)?;
    let (begin, w, who) = one_write_txn(blocks, end_ix, engine, true)?;
    // The same hands began, wrote and ended it (you, or that one agent).
    if who != end_owner {
        return None;
    }
    let end = blocks.remove(end_ix);
    let mut folded = vec![end.id];
    join_inline_begin(&mut blocks[w], engine, &who);
    let write = &mut blocks[w];
    write.input = format!("{}\n{}", write.input.trim_end(), end.input.trim());
    write.statements.extend(end.statements);
    write.lines.extend(end.lines);
    write.ran_as.extend(end.ran_as);
    write.joined.push(JoinedLine { sql: end.input.trim().to_string(), note: note.to_string(), by: who.line_by() });
    if end.txn_end.is_some() {
        write.txn_end = end.txn_end;
    }
    write.folded.push(end.id);
    if let Some(b) = begin {
        folded.push(fold_begin(blocks, b, &who));
        return Some((blocks[b].id, folded));
    }
    Some((blocks[w].id, folded))
}

/// Folds the BEGIN block at `b` into the write block after it (its first
/// line, "typed by you · its time" or "sent by … · its time"); the BEGIN's id.
fn fold_begin(blocks: &mut Vec<Block>, b: usize, who: &Owner) -> u64 {
    let begin = blocks.remove(b);
    let write = &mut blocks[b];
    write.folded.push(begin.id);
    write.input = format!("{}\n{}", begin.input.trim(), write.input);
    write.statements.insert(0, begin.statements[0].clone());
    let mut lines = begin.lines;
    lines.append(&mut write.lines);
    write.lines = lines;
    write.joined.insert(0, JoinedLine { sql: begin.input.trim().to_string(), note: begin_note(who, begin.finished), by: who.line_by() });
    // The transaction opened at the BEGIN's prompt.
    write.at = begin.at;
    begin.id
}

/// TX4: Jnana's own rollback (Auto-rollback, a lost session) of a
/// one-write transaction of yours, the last block(s): `ROLLBACK;` joins the
/// write as a faded last line, `note` after it ("rolled back by Jnana ·
/// left open 5 minutes · 17:47:00"), with a BEGIN you typed before it as its first
/// line. Not one of its statements (you didn't send it). The joined
/// block's id and the BEGIN's id when it folded one.
pub fn join_jnana_rollback(blocks: &mut Vec<Block>, note: &str, out: Vec<Line>, engine: jnana_db::Engine) -> Option<(u64, Option<u64>)> {
    let (begin, w, who) = one_write_txn(blocks, blocks.len(), engine, false)?;
    join_inline_begin(&mut blocks[w], engine, &who);
    let write = &mut blocks[w];
    write.input = format!("{}\nROLLBACK;", write.input.trim_end());
    // QA Run 3, B9: its result follows the write's, as a typed or the
    // bar's ROLLBACK's does (`out`: the client's own words for it).
    write.lines.extend(out);
    write.joined.push(JoinedLine { sql: "ROLLBACK;".into(), note: note.to_string(), by: LineBy::Jnana });
    match begin {
        Some(b) => {
            let folded = fold_begin(blocks, b, &who);
            Some((blocks[b].id, Some(folded)))
        }
        None => Some((blocks[w].id, None)),
    }
}

/// COMMIT, ROLLBACK, END or ABORT (not ROLLBACK TO a savepoint).
pub(super) fn is_txn_end(statement: &str) -> bool {
    let s = statement.trim().trim_end_matches(';').trim().to_ascii_uppercase();
    let first = s.split_whitespace().next().unwrap_or_default();
    matches!(first, "COMMIT" | "END" | "ABORT") || (first == "ROLLBACK" && !s.contains(" TO "))
}
