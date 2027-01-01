//! The answers' JSON: rows on show, uncommitted changes, how a transaction
//! ended, and the close of a call that changes or ends.
//!
//! Not here: `tab_state` and `transaction` (`state`), a change that has just
//! run (`ran`), what a commit answers (`agents/table_end.rs`).

use gpui_kit::{AsyncApp, Entity};
use jnana_query::{EndedBy, LastEnd, PendingChange, PendingState, QueryTab};
use serde_json::{Value, json};

use super::super::ClientId;
use super::super::tab_state::Who;
use super::reach::on_the_way;
use super::state::{Watched, absorb, me_and_session, state_json, transaction_of, who};

/// The rows on show from `offset`, at most `max`: what was returned, what
/// the tab shows, whether more are in the tab (read them with offset) and
/// whether the server may have more (the limit was reached).
pub(super) fn rows_json(client: ClientId, tab: &Entity<QueryTab>, offset: usize, max: usize, cx: &mut AsyncApp) -> Value {
    let tab_state = cx.update(|cx| state_json(client, tab, cx));
    let me = cx.update(|cx| me_and_session(client, cx).1);
    let mut out = cx.update(|cx| {
        let controls = tab.read(cx).results_controls().clone();
        let c = controls.read(cx);
        match c.agent_rows(offset.saturating_add(max), cx) {
            None => json!({ "rows": [], "returned": 0, "shown": 0 }),
            Some(r) => {
                // The rows hold the new values of uncommitted changes;
                // `uncommitted` marks those rows.
                let rows: Vec<Vec<Option<String>>> = r.rows.into_iter().skip(offset).collect();
                let pending_rows: Vec<bool> = r.pending.into_iter().skip(offset).collect();
                let mut out = json!({
                    // The query these rows came from, not the one the line
                    // may hold since.
                    "sql": c.rows_sql(cx),
                    "columns": r.columns,
                    "types": r.types,
                    "keys": r.keys,
                    "not_null": r.not_null,
                    "offset": offset,
                    "rows": rows,
                    "uncommitted": pending_rows,
                    "empty": r.empty,
                    "uncommitted_changes": pending_json(&c.agent_pending_changes(cx), &me),
                });
                let limit = c.older_rows_query(cx).map_or(c.query().limit, |q| q.limit);
                page(&mut out, offset, r.shown, r.truncated, limit);
                // Added rows are named too, by number "new3".
                let added: serde_json::Map<String, Value> = r.added.iter().map(|(row, id)| (row.to_string(), json!(new_name(*id)))).collect();
                if !added.is_empty() {
                    out["added"] = Value::Object(added);
                }
                if let Some(after) = c.agent_after_save(cx) {
                    add_after_save(&mut out, &after);
                }
                if let Some(end) = c.agent_last_end() {
                    out["last_end"] = end_json(end, &me);
                }
                if r.unshown > 0 {
                    out["values_not_shown"] = json!(jnana_query::not_shown_note(r.unshown));
                }
                // Said only when so: the rows here are not all the query's.
                if r.still_loading {
                    out["still_loading"] = json!(true);
                }
                if r.stopped_early {
                    out["stopped_early"] = json!(true);
                }
                out
            }
        }
    });
    out["tab_state"] = tab_state;
    out["transaction"] = cx.update(|cx| transaction_of(tab, &me, cx));
    let coming = cx.update(|cx| on_the_way(tab, cx));
    if coming {
        out["rows_match_sql"] = json!(false);
        out["note"] = json!("The table query hasn't finished (it runs, or waits for an edit's statement): don't act on these rows or their numbers, read again.");
    } else {
        // A newer query in the line that brought nothing: which, and why.
        let newer = cx.update(|cx| {
            let tab = tab.read(cx);
            let c = tab.results_controls().read(cx);
            c.older_rows_query(cx)?;
            let why = match tab.refuses_runs(cx) {
                Some(why) => format!(", because {why}"),
                None if c.load_failed() => ", because it was refused, cancelled or failed".to_string(),
                None => String::new(),
            };
            Some((c.table_sql(cx)?, why))
        });
        if let Some((sql, why)) = newer {
            out["not_run_query"] = json!(sql);
            out["note"] = json!(format!("\"sql\" is the query these rows came from. The tab's query line holds a newer one (\"not_run_query\") that has not run{why}: its filters, sort and limit are not in these rows."));
        }
        for change in out.get_mut("uncommitted_changes").and_then(Value::as_array_mut).into_iter().flatten() {
            if change["row"].is_null() {
                change["in_results"] = json!(false);
            }
        }
        // The row numbers this session holds are now these.
        cx.update(|cx| {
            let session = me_and_session(client, cx).1;
            cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default().0.gave_rows(&session);
        });
    }
    out
}

/// The uncommitted changes, cell by cell: row (a shown row's number),
/// column, old → new, whose ("you": the agent of session `me`), and where
/// each stands: run in the open transaction, running, or kept and not run.
pub(super) fn pending_json(changes: &[PendingChange], me: &str) -> Value {
    json!(changes
        .iter()
        .map(|p| {
            let mut change = json!({
                "id": format!("c{}", p.id),
                "kind": p.kind,
                "row": p.row,
                "column": p.column,
                "old": p.old,
                "new": p.new,
                "by": who(p).told(me),
                "state": match p.state {
                    PendingState::Ran => "ran",
                    PendingState::Running => "running",
                    PendingState::NotRun => "not_run",
                    PendingState::Unknown => "unknown",
                },
            });
            if let Some(id) = p.new_row {
                change["added"] = json!(new_name(id));
            }
            // With no row number, its key names it.
            if p.row.is_none() && !p.key.is_empty() {
                change["key"] = object(&p.key);
            }
            change
        })
        .collect::<Vec<_>>())
}

/// How the tab's last transaction ended, as told to the agent of session
/// `me`: `end`, `by` ("you", "user", "jnana" or an agent), `cause` when
/// Jnana ended it, `at` and the `rows` it held.
pub(super) fn end_json(end: &LastEnd, me: &str) -> Value {
    let by = match &end.by {
        EndedBy::User => "user".to_string(),
        EndedBy::Jnana => "jnana".to_string(),
        EndedBy::Agent { session, name } => Who::Agent { session: session.clone(), name: name.clone() }.told(me),
    };
    let mut out = json!({ "end": end.end, "by": by, "at": end.at, "rows": end.rows });
    if let Some(cause) = end.cause {
        out["cause"] = json!(cause);
    }
    out
}

/// How added row `id` is named to an agent.
pub(super) fn new_name(id: usize) -> String {
    format!("new{id}")
}

/// Column and value pairs as a JSON object.
pub(super) fn object(values: &[(String, Option<String>)]) -> Value {
    Value::Object(values.iter().map(|(c, v)| (c.clone(), json!(v))).collect())
}

/// What the grid holds after edits ran: `after_edit`, and `rows_match_sql`
/// false when the rows on show are not what `sql` would return now.
fn add_after_save(out: &mut Value, after: &jnana_query::AfterSave) {
    let mut v = serde_json::Map::new();
    if let Some(message) = &after.message {
        v.insert("message".into(), json!(message));
        out["rows_match_sql"] = json!(false);
    }
    for (key, rows) in [
        ("no_longer_match", &after.no_longer_match),
        ("may_be_out_of_order", &after.may_be_out_of_order),
        ("not_found", &after.not_found),
        ("shows_typed_values", &after.shows_typed),
        ("cannot_edit", &after.cannot_edit),
    ] {
        if !rows.is_empty() {
            v.insert(key.into(), json!(rows));
        }
    }
    if !v.is_empty() {
        out["after_edit"] = Value::Object(v);
    }
}

/// The paging fields of a rows answer: `returned` (rows in it), `shown`
/// (rows the tab shows), `more_in_tab` and the `next_offset` to read them,
/// and `more_on_server` (the tab knows the server likely has more: raise or
/// drop the limit), `limit_reached` when that is the table query's limit.
fn page(out: &mut Value, offset: usize, shown: usize, cut: bool, limit: Option<usize>) {
    let returned = out["rows"].as_array().map_or(0, Vec::len);
    let more_in_tab = offset + returned < shown;
    let limit_reached = cut && limit.is_some_and(|l| shown >= l);
    out["returned"] = json!(returned);
    out["shown"] = json!(shown);
    out["more_in_tab"] = json!(more_in_tab);
    if more_in_tab {
        out["next_offset"] = json!(offset + returned);
    }
    out["limit"] = json!(limit);
    out["limit_reached"] = json!(limit_reached);
    out["more_on_server"] = json!(cut);
}

/// A call's answer: its step, the transaction and `tab_state`.
pub(super) fn answered(client: ClientId, tab: &Entity<QueryTab>, step: u32, mut out: Value, cx: &mut AsyncApp) -> Value {
    cx.update(|cx| {
        let me = me_and_session(client, cx).1;
        absorb(client, tab, cx);
        out["step"] = json!(step);
        out["transaction"] = transaction_of(tab, &me, cx);
        out["tab_state"] = state_json(client, tab, cx);
        out
    })
}

/// "connection to Shop is lost; these are the rows loaded at 17:20".
pub(super) fn loaded_rows_note(down: &Value, at: Option<chrono::DateTime<chrono::Local>>) -> String {
    let name = down["connection"].as_str().unwrap_or("the connection");
    let state = if down["status"] == "reconnecting" {
        "reconnecting"
    } else if down["needs"].is_string() {
        "not connected"
    } else {
        "lost"
    };
    match at {
        Some(at) => format!("connection to {name} is {state}; these are the rows loaded at {}", crate::agents::sessions::clock(at)),
        None => format!("connection to {name} is {state}; these are the rows loaded before"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows cut to max_rows say so; a reached limit means more on the server.
    #[test]
    fn rows_say_what_is_left() {
        let mut out = json!({ "rows": vec![json!([]); 50] });
        page(&mut out, 0, 100, true, Some(100));
        assert_eq!((out["returned"].as_u64(), out["shown"].as_u64(), out["more_in_tab"].as_bool()), (Some(50), Some(100), Some(true)));
        assert_eq!(out["next_offset"], 50);
        assert_eq!((out["limit_reached"].as_bool(), out["more_on_server"].as_bool()), (Some(true), Some(true)));
        // Load all fetched everything: the limit's size says nothing.
        let mut all = json!({ "rows": vec![json!([]); 50] });
        page(&mut all, 0, 2_500, false, Some(1_000));
        assert_eq!((all["limit_reached"].as_bool(), all["more_on_server"].as_bool()), (Some(false), Some(false)));
        let mut last = json!({ "rows": vec![json!([]); 50] });
        page(&mut last, 50, 100, false, Some(500));
        assert_eq!((last["more_in_tab"].as_bool(), last["more_on_server"].as_bool()), (Some(false), Some(false)));
        assert!(last.get("next_offset").is_none());
    }

    /// table_read echoes each uncommitted change, old to new, whose it is and
    /// where it stands.
    #[test]
    fn pending_changes_say_old_new_whose_and_state() {
        let change = jnana_query::PendingChange {
            kind: "update",
            row: Some(2),
            key: Vec::new(),
            column: Some("note".into()),
            old: Some("a".into()),
            new: None,
            state: jnana_query::PendingState::NotRun,
            by: None,
            session: None,
            new_row: None,
            id: 3,
        };
        let v = pending_json(&[change], "s1");
        assert_eq!(v[0], json!({ "id": "c3", "kind": "update", "row": 2, "column": "note", "old": "a", "new": null, "by": "user", "state": "not_run" }));
    }

    /// The stuck fix: rows already loaded are read while the connection is
    /// down, said as such and when they were loaded.
    #[test]
    fn rows_read_while_down_say_when_they_were_loaded() {
        use chrono::TimeZone as _;
        let at = chrono::Local.with_ymd_and_hms(2026, 12, 18, 17, 20, 0).unwrap();
        let local = at.format("%H:%M %:z").to_string();
        let lost = json!({ "status": "not_connected", "connection": "Shop" });
        assert_eq!(loaded_rows_note(&lost, Some(at)), format!("connection to Shop is lost; these are the rows loaded at {local}"));
        let connecting = json!({ "status": "reconnecting", "connection": "Shop" });
        assert_eq!(loaded_rows_note(&connecting, Some(at)), format!("connection to Shop is reconnecting; these are the rows loaded at {local}"));
        assert_eq!(loaded_rows_note(&lost, None), "connection to Shop is lost; these are the rows loaded before");
    }
}
