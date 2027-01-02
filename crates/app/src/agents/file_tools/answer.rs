//! `run_file`'s answer for the statements that ran: one entry per statement
//! (name, status, rows, error with its place in the file, output), the
//! run's status, and the file session's open transaction.
//!
//! Not here: what didn't run (`unsent.rs`), what was asked of the user
//! (`confirm.rs`), or the run's data (`file_run.rs`).

use serde_json::{Value, json};

use super::file_run::Ran;
use super::naming::{Cut, name_in_file, statement_line};
use super::near_offset;

/// `run_file`'s `transaction`, as run's: the file session's open one, with
/// this `file` (waiting for the user: `next` wait_transaction, `next_args`
/// `{file}`), or `{open: false}`.
pub(super) fn file_transaction(txn: Option<Value>, file: u64) -> Value {
    let Some(mut txn) = txn else { return json!({ "open": false }) };
    // Its next call names this file: wait_transaction { file }.
    txn["file"] = json!(file);
    if txn["next"] == json!("wait_transaction") {
        txn["next_args"] = json!({ "file": file });
    }
    // Nothing to save in it (0 writes, or aborted): the agent ends it, in
    // the file's own session, with wait_transaction's rollback (no card).
    if txn["next"] == json!("ROLLBACK") {
        txn["how"] = json!("wait_transaction with rollback: true rolls back the file's transaction now, without a card.");
        txn["next_args"] = json!({ "tool": "wait_transaction", "file": file, "rollback": true });
    }
    txn
}

/// The error of a failed file statement in run's shape: `code`,
/// `message` (the server's words, without the driver's POSITION line),
/// `db_code`/`sqlstate`/`detail`/`db_hint` and `position` (line and
/// column in the statement) when the server gave them.
fn file_error(text: &str) -> Value {
    let text = jnana_db::error::without_position(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut e = json!({ "code": "db_error", "message": text.trim_end() });
    if let Some(parts) = crate::agents::tools::db_error_of(&lines) {
        crate::agents::tools::add_error_parts(&mut e, &parts);
    }
    e
}

/// Takes `result`'s own typed rows out of it (returned), and puts each of
/// its `more_results`' on that entry, under the names used everywhere.
fn typed_in_place(result: &mut Value) -> Option<Value> {
    let fields = result.as_object_mut()?;
    for more in fields.get_mut("more_results").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(entry) = more.as_object_mut()
            && let Some(Value::Object(typed)) = entry.remove("typed")
        {
            entry.extend(typed);
        }
    }
    fields.remove("typed")
}

/// `run_file`'s answer: one entry per statement that ran (its name from
/// the file, status, rows or rows changed, message, time; the result
/// shown, cut as in run, on its own entry), `status` (`failed` with the
/// first error in run's shape), and the tab's Messages.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_file_answer(
    step: u32,
    timed_out: bool,
    ran: &[Ran],
    shown: usize,
    result: Option<Value>,
    error_text: Option<&str>,
    messages: Vec<Value>,
    file_text: &str,
    cut: impl Into<Cut>,
) -> Value {
    let cut = cut.into();
    let mut error: Option<Value> = None;
    let statements: Vec<Value> = ran
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let name = r.statement.and_then(|ix| name_in_file(file_text, ix, cut));
            let status = match r.body {
                "pending" => "running",
                "error" => "failed",
                _ => "done",
            };
            // Its own error when the receipt has one; else the tab's (the
            // first error).
            let own_error = r.error_text.as_deref().or(if error.is_none() { error_text } else { None });
            let message = match (r.body, r.rows, r.affected) {
                ("rows", Some(n), _) => Some(format!("{n} row{}", if n == 1 { "" } else { "s" })),
                ("affected", _, Some(n)) => Some(format!("{n} row{} changed", if n == 1 { "" } else { "s" })),
                ("error", _, _) => own_error.map(|t| jnana_db::error::without_position(t).lines().next().unwrap_or_default().to_string()),
                _ => None,
            };
            let mut v = json!({
                "statement": r.statement.map(|ix| ix + 1),
                "name": name,
                "sql": r.sql,
                "status": status,
                "row_count": r.rows,
                "rows_changed": r.affected,
                "message": message,
                "elapsed_ms": r.elapsed_ms,
            });
            if r.body == "error"
                && let Some(text) = own_error
            {
                let mut e = file_error(text);
                // Characters before the spot (0-based): the receipt's is;
                // the driver's (POSITION) is 1-based.
                let at = r
                    .position
                    .or_else(|| crate::agents::tools::db_error_of(&text.lines().collect::<Vec<_>>()).and_then(|p| p.position).map(|p| p.saturating_sub(1)))
                    // MySQL / MariaDB say where by its text: "near 'SELEC 1'".
                    .or_else(|| near_offset(text, &r.sql));
                let first = r.statement.and_then(|ix| statement_line(file_text, ix, cut));
                if let Some(at) = at {
                    let (line, column) = crate::agents::tools::line_column(&r.sql, at);
                    e["position"] = json!({ "line": line, "column": column, "exact": true });
                    // Where that is in the file (its line, as the editor numbers it).
                    if let Some(first) = first {
                        e["position"]["file_line"] = json!(first + line - 1);
                    }
                } else if let Some(first) = first {
                    // The database gave no spot (Oracle's ORA-00900 has
                    // none): the statement's first line, said as such (live
                    // Oracle retest: no file_line or position at all).
                    e["position"] = json!({ "line": 1, "column": null, "exact": false, "file_line": first, "note": "The database didn't say where in the statement; this is the statement's first line." });
                }
                if let Some(first) = first {
                    e["file_line"] = e["position"]["file_line"].clone();
                    e["statement_line"] = json!(first);
                }
                v["error"] = e.clone();
                if error.is_none() {
                    error = Some(e);
                }
            }
            if let Some(p) = &r.printed {
                v["output"] = p["output"].clone();
                v["notices"] = p["notices"].clone();
            }
            if let Some(rows) = &r.result {
                v["result"] = rows.clone();
            } else if i == shown && r.body == "rows" {
                v["result"] = result.clone().unwrap_or(Value::Null);
            }
            // The first result's typed rows are the statement's own; a later
            // one's (a CALL's) are on its entry of `more_results`.
            if let Some(Value::Object(typed)) = v.get_mut("result").and_then(typed_in_place)
                && let Some(fields) = v.as_object_mut()
            {
                fields.extend(typed);
            }
            v
        })
        .collect();
    let failed = statements.iter().filter(|s| s["status"] == "failed").count();
    // QA Run 11: some failed and some ran: said so at the top, never just
    // "failed" or "done".
    let status = if timed_out {
        "running"
    } else if failed > 0 && failed < statements.len() {
        "completed_with_errors"
    } else if failed > 0 {
        "failed"
    } else {
        "done"
    };
    let failed_message = statements.iter().find(|s| s["status"] == "failed").map(|s| {
        let total = statements.len();
        let noun = if total == 1 { "statement" } else { "statements" };
        let why = s["error"]["message"].as_str().map(|m| format!(": {}", m.trim())).unwrap_or_default();
        format!("{failed} of {total} {noun} failed{why}")
    });
    let names: Vec<Value> = statements.iter().map(|s| s["name"].clone()).collect();
    // The statements hold their typed rows: not twice.
    let mut result = result;
    result.as_mut().and_then(typed_in_place);
    let mut out = json!({
        "step": step,
        "status": status,
        "running": timed_out,
        "failed": failed,
        "statements": statements,
        "names": names,
        "messages": messages,
        "result": result,
    });
    if let Some(m) = failed_message {
        out["message"] = json!(m);
    }
    if let Some(e) = error {
        out["error"] = e;
    } else if let Some(text) = error_text.filter(|_| ran.is_empty()) {
        // Refused before any statement ran: the tab's own words.
        out["status"] = json!("failed");
        out["failed"] = json!(1);
        out["error"] = json!({ "code": "refused", "message": text });
    }
    out
}
