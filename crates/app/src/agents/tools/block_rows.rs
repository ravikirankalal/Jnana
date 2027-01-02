//! The typed rows of an answer's terminal blocks: which blocks get them (only
//! those the asking session ran itself) and their conversion, made off the UI
//! thread from cheap copies of the blocks' tables.
//!
//! Not here: a block as text (`block_json.rs`), what a column's values become
//! (`rows_json.rs`), or a file run's rows (`run_file`).

use std::collections::HashMap;

use gpui_kit::{App, AppContext as _, AsyncApp, Entity, EntityId, Global};
use jnana_terminal::{Block, RunBy, Table, TerminalTab};
use serde_json::{Value, json};

use super::rows_json::{MAX_BYTES, MAX_ROWS, add_rows};
use crate::agents::{ClientId, Hub};

/// The rows' values one answer of several blocks holds.
const ANSWER_BYTES: usize = 2 * MAX_BYTES;

/// Which session ran each block an agent ran, by terminal and block. A
/// resumed session keeps its token, so its blocks stay its own; another
/// session, one of the same program included, is never it. Kept in memory
/// only: after a restart no block's session is known, and it reads as text.
#[derive(Default)]
struct RanBy(HashMap<(EntityId, u64), String>);
impl Global for RanBy {}

impl RanBy {
    /// The agent's blocks in `out`, a run of `session`'s, are its own; one
    /// already known keeps its session.
    fn claim(&mut self, tab: EntityId, out: &Value, session: &str) {
        for block in out["blocks"].as_array().into_iter().flatten().filter(|b| b["by"] == "agent") {
            if let Some(id) = block["block"].as_u64() {
                self.0.entry((tab, id)).or_insert_with(|| session.to_string());
            }
        }
    }

    fn ran(&self, tab: EntityId, block: u64, session: &str) -> bool {
        self.0.get(&(tab, block)).is_some_and(|by| by == session)
    }
}

/// Terminal `tab` closed: its blocks go with it.
pub(crate) fn forget_tab_rows(tab: EntityId, cx: &mut App) {
    if cx.try_global::<RanBy>().is_some() {
        cx.global_mut::<RanBy>().0.retain(|(of, _), _| *of != tab);
    }
}

/// Session `token` ended for good: nobody asks for its blocks' rows again.
pub(crate) fn forget_session_rows(token: &str, cx: &mut App) {
    if cx.try_global::<RanBy>().is_some() {
        cx.global_mut::<RanBy>().0.retain(|_, by| by != token);
    }
}

/// The table to type for `b`, asked for by the session that ran it or not
/// (`its_own`): only of a run of the agent's, never of what the user ran.
fn typed_table(b: &Block, its_own: bool) -> Option<&Table> {
    b.table.as_ref().filter(|t| its_own && b.by() == RunBy::Agent && !t.is_empty())
}

/// One block's table, to type away from the UI thread (its rows are shared,
/// not copied).
struct Job {
    /// Its place in the answer's `blocks`.
    at: usize,
    table: Table,
    several: bool,
}

/// The typed fields of each job's block, the newest block first to the
/// answer's room.
fn typed(jobs: Vec<Job>) -> Vec<(usize, Value)> {
    let mut budget = ANSWER_BYTES;
    jobs.into_iter()
        .rev()
        .map(|job| {
            let result = job.table.first_rows_result_set(MAX_ROWS);
            let mut out = json!({});
            budget -= add_rows(&mut out, &result.columns, result.cells.chunks(result.columns.len()), job.table.rows.len(), job.table.cut, budget);
            if job.several {
                let note = out["rows_note"].as_str().map_or_else(String::new, |n| format!("{n} "));
                out["rows_note"] = json!(format!("{note}rows are the last result's; earlier ones are in output only."));
            }
            (job.at, out)
        })
        .collect()
}

fn jobs(out: &Value, client: ClientId, tab: &Entity<TerminalTab>, ran_now: bool, cx: &mut App) -> Vec<Job> {
    let Some(session) = Hub::global(cx).read(cx).session_token(client) else { return Vec::new() };
    let id = tab.entity_id();
    if ran_now {
        cx.default_global::<RanBy>().claim(id, out, &session);
    }
    let Some(owners) = cx.try_global::<RanBy>() else { return Vec::new() };
    let t = tab.read(cx);
    let blocks = out["blocks"].as_array().into_iter().flatten().enumerate();
    blocks
        .filter_map(|(at, block)| {
            let n = block["block"].as_u64()?;
            let b = t.block_by_id(n)?;
            let table = typed_table(b, owners.ran(id, n, &session))?.clone();
            Some(Job { at, table, several: b.statements.len() > 1 })
        })
        .collect()
}

/// Puts the typed rows on those blocks of `out` (of `tab`) that `client`'s
/// session ran. `ran_now`: `out` is the answer of a run it just made, whose
/// agent blocks are thereby its own.
pub(in crate::agents) async fn attach_rows(out: &mut Value, client: ClientId, tab: &Entity<TerminalTab>, ran_now: bool, cx: &mut AsyncApp) {
    let jobs = cx.update(|cx| jobs(out, client, tab, ran_now, cx));
    if jobs.is_empty() {
        return;
    }
    let made = cx.background_spawn(async move { typed(jobs) }).await;
    let Some(blocks) = out.get_mut("blocks").and_then(Value::as_array_mut) else { return };
    for (at, fields) in made {
        if let (Some(Value::Object(block)), Value::Object(fields)) = (blocks.get_mut(at), fields) {
            block.extend(fields);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(by_agent: bool) -> Block {
        let mut b = Block::new(1, "shop=>".into(), "select id from t".into());
        b.table = Some(Table { columns: vec!["id".into()], types: vec!["int4".into()], rows: vec![vec![Some("1".into())]].into(), ..Default::default() });
        if by_agent {
            b.agent = Some(jnana_terminal::BlockAgent {
                name: "Claude Code".into(),
                reason: "Look".into(),
                step: None,
                from_history: false,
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
    }

    /// What the user ran reaches an agent as text, whoever asks.
    #[test]
    fn a_users_block_has_no_typed_rows() {
        assert!(typed_table(&block(false), true).is_none());
        assert!(typed_table(&block(true), true).is_some());
        assert!(typed_table(&block(true), false).is_none(), "another session's");
        let made = typed(vec![Job { at: 0, table: block(true).table.unwrap(), several: false }]);
        assert_eq!(made[0].1["rows"], json!([{ "id": 1 }]));
    }

    /// Two sessions of one program in one terminal: each is given typed rows
    /// of its own runs only, and a block of unknown session of neither.
    #[test]
    fn typed_rows_go_to_the_session_that_ran_the_block() {
        let tab = EntityId::from(7u64);
        let ran = |id: u64| json!({ "blocks": [{ "block": id, "by": "agent" }] });
        let mut owners = RanBy::default();
        owners.claim(tab, &ran(1), "as_first");
        owners.claim(tab, &ran(2), "as_second");
        // Seen again in the other's answer, it keeps its session.
        owners.claim(tab, &ran(1), "as_second");
        let of = |session: &str| [1, 2, 3].map(|n| owners.ran(tab, n, session));
        assert_eq!(of("as_first"), [true, false, false]);
        assert_eq!(of("as_second"), [false, true, false]);
        assert!(!owners.ran(EntityId::from(8u64), 1, "as_first"), "another terminal's block 1");
    }
}
