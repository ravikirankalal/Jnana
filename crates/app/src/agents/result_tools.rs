//! Results in the form that fits (phase 9b, board "Results in the form that
//! fits"): `show_as` switches how a block's result shows (Table, CSV, TSV,
//! Raw, JSON, Summary) in the agent's terminals or the user's, and returns
//! it in that form; `export` runs a query again in the agent's terminal and
//! writes every row to the connection's exports folder.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_terminal::{RunBy, ShowAs, TerminalTab};
use serde_json::{Value, json};

use super::collab_tools::{begin_step, set_state};
use super::errors::{AgentError, Code, bad_args, busy, err, window_gone};
use super::tools::{Res, readable_terminal, show_tab, sleep, str_arg};
use super::{ClientId, Target};
use crate::agent_steps::{AgentState, AgentSteps};

pub const TOOLS: [&str; 2] = ["show_as", "export"];

/// What `show_as` returns of the result, at most.
const MAX_TEXT: usize = 20_000;
/// How long `export` waits by default.
const EXPORT_WAIT: Duration = Duration::from_secs(60);

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    Some(match tool {
        "show_as" => show_as(client, args, t, cx),
        "export" => export(client, args, t, cx).await,
        _ => return None,
    })
}

/// `args["block"]`: an id, or "last".
fn block_of(tab: &Entity<TerminalTab>, args: &Value, cx: &mut AsyncApp) -> Result<u64, AgentError> {
    match args.get("block") {
        Some(Value::String(s)) if s == "last" => cx.update(|cx| tab.read(cx).blocks().last().map(|b| b.id)).ok_or_else(|| bad_args("block", "the terminal has no blocks yet")),
        Some(v) => v.as_u64().ok_or_else(|| bad_args("block", "\"block\" is a block id, or \"last\"")),
        None => Err(bad_args("block", "\"block\" is required: a block id from run or read_terminal, or \"last\"")),
    }
}

/// `show_as`'s form, from `as`.
fn form_arg(args: &Value) -> Result<ShowAs, AgentError> {
    let word = str_arg(args, "as").ok_or_else(|| bad_args("as", "\"as\" is required: table, csv, tsv, raw, json or summary"))?;
    ShowAs::parse(word).ok_or_else(|| bad_args("as", format!("\"{word}\" isn't a form; use table, csv, tsv, raw, json or summary")))
}

/// `export`'s format: TSV (`true`) or CSV, the default.
fn tsv_arg(args: &Value) -> Result<bool, AgentError> {
    match str_arg(args, "format").unwrap_or("csv").to_lowercase().as_str() {
        "csv" => Ok(false),
        "tsv" => Ok(true),
        other => Err(bad_args("format", format!("\"{other}\" can't be exported yet; use csv or tsv"))),
    }
}

fn show_as(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let form = form_arg(args)?;
    // The answer says the form in the caller's word: the bar calls "table"
    // Raw and "raw" Unaligned.
    let word = str_arg(args, "as").unwrap_or_default().trim().to_string();
    let tab = readable_terminal(client, args, t, cx)?;
    show_tab(&tab, t, cx)?;
    let block = block_of(&tab, args, cx)?;
    cx.update(|cx| tab.update(cx, |tab, cx| tab.set_show_as(block, form, cx))).map_err(|e| bad_args("block", e))?;
    let text = cx.update(|cx| tab.read(cx).shown_result(block)).unwrap_or_default();
    let truncated = text.len() > MAX_TEXT;
    let text: String = if truncated { text.chars().take(MAX_TEXT).collect() } else { text };
    Ok(json!({ "block": block, "show_as": word, "text": text, "truncated": truncated }))
}

/// `<jnana folder>/exports/<name>_<date>.<ext>`, numbered when it exists.
fn export_path(folder: &Path, name: &str, ext: &str) -> PathBuf {
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    let clean = if clean.trim_matches('_').is_empty() { "result".to_string() } else { clean };
    let date = chrono::Local::now().format("%Y-%m-%d");
    let dir = folder.join("exports");
    let mut path = dir.join(format!("{clean}_{date}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{clean}_{date}-{n}.{ext}"));
        n += 1;
    }
    path
}

/// The table a query reads first ("orders" of `SELECT … FROM orders …`).
fn table_of(sql: &str) -> Option<String> {
    let lower = sql.to_lowercase();
    let at = lower.find(" from ")? + 6;
    let name = sql[at..].split_whitespace().next()?;
    Some(name.rsplit('.').next().unwrap_or(name).trim_matches(|c: char| c == '"' || c == '`' || c == ';' || c == '(' || c == ')').to_string())
}

async fn export(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let reason = str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: one sentence the user reads above the export"))?.to_string();
    let tab = cx.update(|cx| super::tools::terminal_on(client, args, cx))?;
    // With file + statement: that statement of the file. It runs again in
    // your terminal's session, which can't see the file's uncommitted rows:
    // refused while the file's transaction is open.
    let from_file = super::file_tools::file_statement(client, args, t, cx)?;
    // One with no writes (BEGIN; SELECT …, or aborted by an error before
    // any) hides no rows: the terminal's session sees what it would
    // (explore-pg trace: refused with writes: 0, and the agent waited).
    let file_txn = from_file.as_ref().and_then(|f| f.txn.clone());
    let holds_writes = |t: &Value| t["writes"].as_u64().is_none_or(|n| n > 0);
    if let Some(txn) = file_txn.as_ref().filter(|t| holds_writes(t)) {
        return Err(err(
            Code::TransactionOpen,
            "the file's session has a transaction open: export runs the query again in your terminal's session, which doesn't see its uncommitted rows, so the file would hold none of them",
        )
        .hint(format!("commit or roll back first (wait_transaction {{ \"file\": ... }}; writes: {}), then export", txn["writes"])));
    }
    let sql = match (from_file, str_arg(args, "sql")) {
        (Some(f), _) => f.sql,
        (None, Some(sql)) => sql.to_string(),
        (None, None) => {
            let block = block_of(&tab, args, cx).map_err(|_| bad_args("sql", "give \"sql\" (a query), or \"block\" (one of yours that ran one)"))?;
            cx.update(|cx| tab.read(cx).block_by_id(block).and_then(|b| b.statements.last().cloned()))
                .ok_or_else(|| bad_args("block", format!("block {block} ran no statement to export")))?
        }
    };
    let tsv = tsv_arg(args)?;
    let (connection, running) = cx.update(|cx| (tab.read(cx).connection(), tab.read(cx).is_running()));
    if running {
        return Err(busy("the terminal is still running; wait for it, or call stop"));
    }
    // It runs the query in the terminal's session.
    if let Some(e) = cx.update(|cx| super::tools::users_txn_refusal(&tab, cx)) {
        return Err(e);
    }
    let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
    let name = str_arg(args, "name").map(str::to_string).or_else(|| table_of(&sql)).unwrap_or_else(|| "result".into());
    let path = export_path(&folder, &name, if tsv { "tsv" } else { "csv" });
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (step, entry) = begin_step(&tab, RunBy::Agent, &format!("Exported to exports/{file}"), &reason, AgentState::Working("Exporting".into()), cx);
    show_tab(&tab, t, cx)?;
    let started = cx
        .update_window(t.window, |_, window, cx| {
            // Under the agent's own name, never taken for a second party.
            let mark = super::allow::named_mark(Default::default(), client, cx);
            tab.update(cx, |tab, cx| {
                tab.mark_next_run(mark);
                tab.export_for_agent(&sql, path.clone(), tsv, &reason, Some(step), window, cx)
            })
        })
        .map_err(window_gone)?;
    if !started {
        set_state(&tab, AgentState::Idle, cx);
        let why = cx.update(|cx| tab.read(cx).agent_run_blocked());
        return Err(super::tools::run_blocked(why, "the terminal couldn't start the export now; try again in a moment"));
    }
    let block_id = cx.update(|cx| tab.read(cx).blocks().last().map(|b| b.id));
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, entry, |e| e.block = block_id, cx)));
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(EXPORT_WAIT.as_millis() as u64));
    let begun = Instant::now();
    while cx.update(|cx| tab.read(cx).is_running()) && begun.elapsed() < wait {
        sleep(cx, Duration::from_millis(50)).await;
    }
    set_state(&tab, AgentState::Idle, cx);
    let done = !cx.update(|cx| tab.read(cx).is_running());
    let block = cx.update(|cx| block_id.and_then(|id| tab.read(cx).block_by_id(id)).map(|b| super::tools::tab_block_json(tab.entity_id(), b, cx)));
    let bytes = std::fs::metadata(&path).map(|m| m.len()).ok();
    let rows = std::fs::File::open(&path).and_then(|f| data_rows(BufReader::new(f), tsv)).ok();
    // What the block says of values written rounded, column names and all.
    let rounded = cx.update(|cx| {
        let b = block_id.and_then(|id| tab.read(cx).block_by_id(id))?;
        b.lines.iter().find(|l| l.text.starts_with(jnana_db::FLOAT_ROUNDED)).map(|l| l.text.clone())
    });
    let mut out = export_answer(step, done, &path.display().to_string(), bytes, rows, block.as_ref(), rounded.as_deref());
    // The file's transaction (no writes) is still open: said, with how to
    // end it.
    if let Some(mut txn) = file_txn {
        let unknown = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).is_some_and(|p| super::wait_tools::zero_is_unknown(p.engine)));
        let holds = if txn["aborted"] == json!(true) {
            ", with no writes (aborted by an error): the export ran in your terminal's session, which sees the same rows.".to_string()
        } else if unknown {
            format!(": {}. The export ran in your terminal's session, which doesn't see what that one hasn't committed.", super::wait_tools::WRITES_UNKNOWN)
        } else {
            ", with no writes: the export ran in your terminal's session, which sees the same rows.".to_string()
        };
        txn["message"] = json!(format!("The file's session still has a transaction open{holds} To end it: wait_transaction {{ file, rollback: true }}."));
        out["file_transaction"] = txn;
    }
    Ok(out)
}

/// `export`'s answer in Jnana's words (never the server's "Query OK…"):
/// `exported_rows`, `path`, `bytes`; a 0-row export says why it may be
/// empty; a failed one gives the block's error.
fn export_answer(step: u32, done: bool, path: &str, bytes: Option<u64>, rows: Option<usize>, block: Option<&Value>, rounded: Option<&str>) -> Value {
    let mut out = json!({
        "step": step,
        "running": !done,
        "path": path,
        "written": bytes.is_some(),
        "exported_rows": rows,
        "bytes": bytes,
        "block": block.and_then(|b| b["block"].as_u64()),
    });
    if let Some(e) = block.map(|b| &b["error"]).filter(|e| !e.is_null()) {
        out["status"] = json!("failed");
        out["error"] = e.clone();
    } else if done && rows == Some(0) {
        out["status"] = json!("empty");
        out["warning"] = json!("0 rows exported: the query found none in your terminal's session. Rows written but not committed in another session (a file tab, another terminal) aren't seen there.");
    } else {
        out["status"] = json!(if done { "done" } else { "running" });
        if let Some(rounded) = rounded {
            out["warning"] = json!(rounded);
        }
    }
    out
}

/// The data rows of an exported CSV or TSV (its header left out), counting
/// a quoted value's line breaks as part of its row. Read in pieces: the file
/// may be larger than memory should hold.
fn data_rows(mut file: impl BufRead, tsv: bool) -> std::io::Result<usize> {
    let mut rows: usize = 0;
    let mut quoted = false;
    let mut line_has = false;
    loop {
        let piece = file.fill_buf()?;
        if piece.is_empty() {
            break;
        }
        for &byte in piece {
            match byte {
                b'"' if !tsv => quoted = !quoted,
                b'\n' if !quoted => {
                    if line_has {
                        rows += 1;
                    }
                    line_has = false;
                    continue;
                }
                _ => {}
            }
            line_has = true;
        }
        let read = piece.len();
        file.consume(read);
    }
    if line_has {
        rows += 1;
    }
    Ok(rows.saturating_sub(1))
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({ "type": ["integer", "string"], "description": "A terminal (its handle like t1, id or title). Default: the latest you opened." });
    vec![
        json!({
            "name": "show_as",
            "description": "Shows a block's result as table (the client's own), csv, tsv, raw (|-separated), json or summary (distinct values and NULLs per column), in your terminal or the user's (see list_tabs); the user sees it switch and can switch back. Returns the result in that form (at most 20,000 characters).",
            "inputSchema": { "type": "object", "properties": {
                "block": { "type": ["integer", "string"], "description": "A block id, or \"last\"" },
                "as": { "type": "string", "enum": ["table", "csv", "tsv", "raw", "json", "summary"] },
                "terminal": terminal,
            }, "required": ["block", "as"] },
        }),
        json!({
            "name": "export",
            "description": "Runs a query again in your terminal (opened when you have none) and writes every row (not just the rows shown) to the connection's exports folder (in the Jnana folder), as CSV or TSV with a header. A single value over 256 MiB (or one that can't be read) fails the export, naming its column, and no file is written. Give sql, block to export what one of your blocks ran, or file + statement for a statement of a file tab (refused with transaction_open while that file's transaction is open: your terminal's session can't see its uncommitted rows). Returns status (done, empty, failed, running), exported_rows, path and bytes; 0 rows, and values written rounded (MySQL and MariaDB FLOAT), come with a warning.",
            "inputSchema": { "type": "object", "properties": {
                "sql": { "type": "string" },
                "file": { "type": ["integer", "string"], "description": "Instead of sql: a file tab (handle f1, id, path or title)." },
                "statement": { "type": "integer", "description": "With file: which statement (1-based)." },
                "block": { "type": ["integer", "string"], "description": "Instead of sql: a block id of yours, or \"last\"" },
                "format": { "type": "string", "enum": ["csv", "tsv"] },
                "name": { "type": "string", "description": "The file's name; default: the table it reads" },
                "terminal": terminal,
                "connection": { "type": "string", "description": "Instead of terminal: your terminal on this connection." },
                "reason": { "type": "string", "description": "One sentence the user reads above the export." },
                "wait_ms": { "type": "integer" },
            }, "required": ["reason"] },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::{export_path, form_arg, table_of, tsv_arg};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn show_as_and_export_name_a_bad_argument() {
        use super::super::errors::Code;
        for (e, arg) in [
            (form_arg(&json!({})).unwrap_err(), "as"),
            (form_arg(&json!({ "as": "xml" })).unwrap_err(), "as"),
            (tsv_arg(&json!({ "format": "xlsx" })).unwrap_err(), "format"),
        ] {
            assert_eq!(e.code, Code::BadArgs, "{e}");
            assert_eq!(e.hint, Some(format!("argument: {arg}")));
        }
        assert!(form_arg(&json!({ "as": "csv" })).is_ok());
        assert!(!tsv_arg(&json!({})).unwrap());
        assert!(tsv_arg(&json!({ "format": "TSV" })).unwrap());
    }

    #[test]
    fn names_of_exports() {
        assert_eq!(table_of("SELECT * FROM public.order_items WHERE x").as_deref(), Some("order_items"));
        assert_eq!(table_of("select 1"), None);
        let p = export_path(Path::new("/nowhere/Shop"), "order items", "csv");
        assert!(p.starts_with("/nowhere/Shop/exports"));
        assert!(p.file_name().unwrap().to_string_lossy().starts_with("order_items_"));
    }

    /// export says its rows in Jnana's words; 0 rows warns; a quoted line
    /// break stays in its row.
    #[test]
    fn export_answers_rows_not_the_server_s_words() {
        assert_eq!(super::data_rows("id,note\n1,a\n2,\"x\ny\"\n".as_bytes(), false).unwrap(), 2);
        assert_eq!(super::data_rows("id\tnote\n".as_bytes(), true).unwrap(), 0);
        let block = json!({ "block": 4, "error": null, "output": "Query OK, 3 rows affected" });
        let rounded = "FLOAT values rounded, as the server shows them: price";
        let told = super::export_answer(2, true, "/x/orders.csv", Some(40), Some(3), Some(&block), Some(rounded));
        assert_eq!(told["warning"], rounded);
        let out = super::export_answer(2, true, "/x/orders.csv", Some(40), Some(3), Some(&block), None);
        assert_eq!((out["exported_rows"].as_u64(), out["status"].as_str(), out["block"].as_u64()), (Some(3), Some("done"), Some(4)));
        assert!(!out.to_string().contains("Query OK"));
        let empty = super::export_answer(2, true, "/x/orders.csv", Some(8), Some(0), Some(&block), None);
        assert_eq!(empty["status"], "empty");
        assert!(empty["warning"].as_str().unwrap().contains("0 rows"));
    }
}
