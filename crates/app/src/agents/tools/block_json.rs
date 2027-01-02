//! A terminal block as the agent is told it (JSON), and the error parts
//! read from a failed block's lines. Pure: nothing here touches the app,
//! a window or a database.
//!
//! Not here: choosing a terminal (`terminals.rs`), the transaction the run
//! left (`transaction.rs`), or anything that runs a statement (`run_stages.rs`).

use jnana_db::Engine;
use jnana_terminal::Block;
use serde_json::{Value, json};

use super::MAX_LINES;
use super::rows_json::{MAX_BYTES, MAX_ROWS, add_rows};
use crate::agents::errors::{AgentError, busy};

/// A step's header from its queries' names: the name, or the first and
/// how many more.
pub(in crate::agents) fn step_name(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(one.clone()),
        [first, rest @ ..] => Some(format!("{first} and {} more", rest.len())),
    }
}

/// The error a block reports, from its lines (`true`: an error line): the
/// database's own line (ORA-03405: …, ERROR:  relation …, ERROR 1146 …),
/// not a client's header such as SQL*Plus's "ERROR at line 1:".
pub(in crate::agents) fn error_line(lines: &[(bool, &str)]) -> Option<String> {
    let header = |s: &str| {
        let s = s.trim();
        s.is_empty() || (s.starts_with("ERROR at line ") && s.ends_with(':'))
    };
    let first = lines.iter().position(|(error, _)| *error)?;
    lines[first..].iter().map(|(_, s)| s.trim()).find(|s| !header(s)).or_else(|| Some(lines[first].1.trim())).map(str::to_string)
}

/// Why the terminal refused an agent's run or export (its
/// `agent_run_blocked`): Jnana's question waiting for the user is `busy`
/// in the terminal's words; a running statement or Connect keeps
/// `fallback`.
pub(in crate::agents) fn run_blocked(why: Option<&str>, fallback: &str) -> AgentError {
    match why {
        Some(w) if w.contains("question") => busy(format!("{w}; call again once the user has answered")),
        _ => busy(fallback),
    }
}

/// The error in parts from a failed block's lines (phase 14): the
/// engine's code and SQLSTATE where its text carries them (MySQL's
/// `ERROR 1146 (42S02): …`, Oracle's `ORA-00942: …`, PostgreSQL's
/// `ERROR 23505: …`), and the DETAIL and HINT lines (psql's too).
pub(in crate::agents) fn db_error_of(lines: &[&str]) -> Option<jnana_db::DbError> {
    let coded = (0..lines.len()).find_map(|i| {
        let text = lines[i..].join("\n");
        [Engine::Postgres, Engine::MySql, Engine::Oracle].into_iter().map(|engine| jnana_db::DbError::parse(engine, &text)).find(|e| e.code.is_some())
    });
    let labelled = |label: &str| lines.iter().find_map(|l| l.trim().strip_prefix(label)).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let mut e = coded.unwrap_or_default();
    if e.detail.is_none() {
        e.detail = labelled("DETAIL:");
    }
    if e.hint.is_none() {
        e.hint = labelled("HINT:");
    }
    (e.code.is_some() || e.detail.is_some() || e.hint.is_some()).then_some(e)
}

/// The hint for an Oracle error that a `::` cast in `input` caused.
pub(in crate::agents) fn cast_hint(input: &str, lines: &[&str]) -> Option<&'static str> {
    let oracle_cast_error = lines.iter().any(|l| l.contains("ORA-00923") || l.contains("ORA-00911"));
    (oracle_cast_error && input.contains("::")).then_some("Oracle has no :: cast: use CAST(x AS type)")
}

/// The PostgreSQL driver's `POSITION: 15` line, which
/// [`jnana_db::error::without_position`] drops from what is shown.
pub(in crate::agents) fn is_position_line(text: &str) -> bool {
    jnana_db::error::without_position(text).trim().is_empty() && !text.trim().is_empty()
}

/// 1-based line and column of the 0-based character offset `at` in `stmt`.
pub(in crate::agents) fn line_column(stmt: &str, at: usize) -> (usize, usize) {
    let before: String = stmt.chars().take(at).collect();
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

/// Where an error points in the statement, from psql's lines: `LINE 2:
/// UPDATE t SET nme = 1` then a caret under the spot. 1-based line and
/// column (characters), or `None` when the error names no place.
pub(in crate::agents) fn error_position(lines: &[&str]) -> Option<(usize, usize)> {
    let at = lines.iter().position(|l| l.trim_start().starts_with("LINE "))?;
    let text = lines[at].trim_start();
    let (head, _) = text.split_once(": ")?;
    let line: usize = head.strip_prefix("LINE ")?.trim().parse().ok()?;
    let prefix = head.chars().count() + 2;
    // The caret line: spaces up to the spot under the statement's text.
    let caret = lines.get(at + 1)?;
    let col = caret.chars().position(|c| c == '^')?;
    let indent = lines[at].chars().count() - text.chars().count();
    let column = col.checked_sub(indent + prefix)? + 1;
    // psql cuts long lines with "..." in front: the column is then of the
    // shown text, not the statement.
    Some((line, column))
}

/// `sqlstate`, `db_code`, `detail` and `db_hint` on a `db_error` answer,
/// each only when known; `code` stays "db_error" and `message` the one
/// line it was.
pub(in crate::agents) fn add_error_parts(out: &mut Value, e: &jnana_db::DbError) {
    for (key, value) in [("sqlstate", &e.sqlstate), ("db_code", &e.code), ("detail", &e.detail), ("db_hint", &e.hint)] {
        if let Some(v) = value {
            out[key] = json!(v);
        }
    }
}

/// Who ran a block, in the agent's words: `user` (the user, never "you",
/// which an agent reads as itself), `agent`, `assisted` or `jnana`.
pub(in crate::agents) fn run_by_word(by: jnana_terminal::RunBy) -> &'static str {
    match by {
        jnana_terminal::RunBy::You => "user",
        other => other.word(),
    }
}

/// `named_by` as every answer says it: `agent`, `jnana` or `user`.
pub(in crate::agents) fn named_by_word(by: &jnana_terminal::NameBy) -> &'static str {
    match by {
        jnana_terminal::NameBy::Jnana => "jnana",
        jnana_terminal::NameBy::User => "user",
        jnana_terminal::NameBy::Agent(_) => "agent",
    }
}

/// A block alone: its rows may take all a result may.
pub(in crate::agents) fn block_json(b: &Block) -> Value {
    block_json_within(b, &mut { MAX_BYTES })
}

/// A block of an answer that has `budget` bytes left for rows' values.
pub(in crate::agents) fn block_json_within(b: &Block, budget: &mut usize) -> Value {
    // The terminal's text for an agent: long cells cut, the footer kept,
    // and a note on what was cut and how to get the rest.
    let out = b.agent_output(MAX_LINES);
    let out_ran_as = out.ran_as.clone();
    let error = matches!(b.mark, jnana_terminal::Mark::Error | jnana_terminal::Mark::Refused | jnana_terminal::Mark::Cancelled).then(|| {
        // The driver's "POSITION: n" line is not for reading: dropped.
        let lines: Vec<(bool, &str)> = b
            .lines
            .iter()
            .filter(|l| !is_position_line(&l.text))
            .map(|l| (matches!(l.kind, jnana_terminal::LineKind::Error | jnana_terminal::LineKind::Refused), l.text.as_str()))
            .collect();
        // 14d: the server's refusal is db_error, in its own words. A
        // cancelled block says so, with the server's words when it sent
        // some ("canceling statement due to user request").
        let (code, message) = match b.mark {
            jnana_terminal::Mark::Refused => ("refused", error_line(&lines)),
            jnana_terminal::Mark::Cancelled => ("cancelled", error_line(&lines).or_else(|| Some("Cancelled.".to_string()))),
            _ => ("db_error", error_line(&lines)),
        };
        let mut e = json!({ "code": code, "message": message });
        if b.mark == jnana_terminal::Mark::Error {
            let texts: Vec<&str> = lines.iter().map(|(_, t)| *t).collect();
            // The error the database sent, kept on the block, ahead of
            // what its lines say (psql's lines have no SQLSTATE).
            if let Some(parts) = b.db_error.clone().or_else(|| db_error_of(&texts)) {
                add_error_parts(&mut e, &parts);
            }
            // PostgreSQL's x::type on Oracle fails as a missing FROM or an
            // invalid character: say what to write instead.
            if let Some(hint) = cast_hint(&b.input, &texts) {
                e["hint"] = json!(hint);
            }
            // Where in the statement: the server's position on the failed
            // statement, else psql's LINE n: and caret.
            let from_server = b.db_error.as_ref().and_then(|e| e.position).zip(b.statements.last()).map(|(at, stmt)| line_column(stmt, at));
            if let Some((line, column)) = from_server.or_else(|| error_position(&texts)) {
                e["position"] = json!({ "line": line, "column": column });
            }
        }
        e
    });
    let mut out = json!({
        "block": b.id,
        // Phase 12: the query's name and who gave it (jnana, user, or an agent).
        "name": b.name(),
        // One word everywhere: agent, jnana or user (never the agent's
        // own name, which `by` and the session give).
        "named_by": b.name.as_ref().map(|n| named_by_word(&n.by)),
        // Jnana's automatic COMMIT runs in the agent's terminal but is
        // Jnana's (explore-pg trace: it said agent).
        "by": if b.sent_by().is_some() { "jnana" } else { run_by_word(b.by()) },
        "sent_by": b.sent_by(),
        // How its transaction ended, on every block of it (the write's
        // too): "Saved · committed 17:44 · by …"; null while open.
        "transaction_end": b.txn_line(),
        "input": b.input,
        "reason": b.agent.as_ref().map(|a| a.reason.clone()),
        "step": b.agent.as_ref().and_then(|a| a.step),
        "status": format!("{:?}", b.mark).to_lowercase(),
        "output": out.text,
        "truncated": out.truncated,
        "lines": out.lines,
        "output_note": out.note,
        "error": error,
        "highlight": b.highlight,
        "note": b.note,
        "statements": b.statements,
        // Run 8: elapsed_ms is the user's wait (Enter or send to the last
        // line); server_ms the server's own time; took says where the rest went.
        "elapsed_ms": b.elapsed.as_millis() as u64,
        "server_ms": b.server.map(|d| d.as_millis() as u64),
        "took": b.took,
        "rows_changed": b.rows_changed(),
    });
    // Canvas agent-allow: run without asking by the user's Always allow,
    // never silent. (Jnana's safety questions never ask on an agent's
    // statement, 16 Dec: nothing to say about them.)
    if let Some(always) = b.agent.as_ref().and_then(|a| a.always_allowed.clone()) {
        out["always_allowed"] = json!({ "by": "always_allow", "write": always });
    }
    // The input ended without a terminator: its last statement didn't run.
    // The terminal's own text (the block doesn't say its engine: any of them).
    let unended = |t: &str| [Engine::Postgres, Engine::MySql, Engine::Oracle].into_iter().any(|e| t == jnana_terminal::no_terminator_text(e));
    if let Some(line) = b.lines.iter().find(|l| matches!(l.kind, jnana_terminal::LineKind::Error | jnana_terminal::LineKind::Refused) && unended(&l.text)) {
        out["status"] = json!("incomplete");
        out["error"] = json!({ "code": "incomplete", "message": line.text });
        out["next"] = json!(INCOMPLETE_NEXT);
    }
    // Live QA (13 Dec): a statement the user denied on its card is a block
    // of its own, never sent.
    if b.denied {
        out["status"] = json!("declined");
        out["error"] = json!({ "code": "declined", "message": "Not run: the user chose Deny on its card. Nothing was sent." });
    }
    // What db sent in place of a statement (Oracle's LIMIT as FETCH FIRST).
    if !out_ran_as.is_empty() {
        out["ran_as"] = json!(out_ran_as.iter().map(|r| json!({ "statement": r.statement, "sent": r.sent })).collect::<Vec<_>>());
    }
    // Canvas P12–P14, TX4: the user's one-write transaction reads as this
    // one block: its BEGIN and its end, joined, each with who and when.
    // Jnana's own ROLLBACK is in the input but not in `statements` (the
    // user didn't send it).
    if !b.joined.is_empty() {
        out["joined"] = json!(b.joined.iter().map(|j| json!({ "sql": j.sql, "note": j.note, "by": j.by.word() })).collect::<Vec<_>>());
    }
    // A result's rows, typed, for code to read (the text above is for eyes).
    // Only of the agent's own runs: what the user ran reaches an agent as
    // the text it always did, long values cut.
    if b.by() == jnana_terminal::RunBy::Agent
        && let Some(table) = b.table.as_ref().filter(|t| !t.is_empty())
    {
        let result = table.first_rows_result_set(MAX_ROWS);
        *budget -= add_rows(&mut out, &result.columns, result.cells.chunks(result.columns.len()), table.rows.len(), table.cut, *budget);
        if b.statements.len() > 1 {
            let note = out["rows_note"].as_str().map_or_else(String::new, |n| format!("{n} "));
            out["rows_note"] = json!(format!("{note}rows are the last result's; earlier ones are in output only."));
        }
    }
    // The blocks folded into this one (its BEGIN's, its end's numbers): a
    // run that ended it answers with this block, not one of its own.
    if !b.folded.is_empty() {
        out["folded_blocks"] = json!(b.folded);
    }
    out
}

/// What an agent does with an input that wasn't ended.
pub(in crate::agents) const INCOMPLETE_NEXT: &str = "add ; (or a / line after a PL/SQL block)";
