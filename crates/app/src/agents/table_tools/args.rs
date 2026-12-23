//! Reading a table call's arguments and naming its rows: by number, "new3" or
//! key, held so that a row is found again where it is now.
//!
//! Not here: what each call does with them (`look`, `edit`, `undo`), the tool
//! schemas (the parent).

use gpui_kit::{App, Entity};
use jnana_query::{AgentCell, AgentEdit, AgentFilter, QueryTab, TableRows, filter_op};
use serde_json::Value;

use super::super::errors::{AgentError, Code, bad_args, err};
use super::super::tab_state::RowKey;
use super::tool_list;

/// Rows the tools return by default.
const ROWS: usize = 50;

pub(super) fn filters_arg(args: &Value) -> Result<Option<(Vec<AgentFilter>, bool)>, AgentError> {
    let Some(list) = args.get("filters") else { return Ok(None) };
    let list = list.as_array().ok_or_else(|| bad_args("filters", "\"filters\" is a list of {column, op, value}"))?;
    let mut out = Vec::new();
    for f in list {
        let column = f.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("filters", "each filter needs \"column\""))?.to_string();
        let word = f.get("op").and_then(Value::as_str).unwrap_or("=");
        let op = filter_op(word).ok_or_else(|| bad_args("filters", format!("\"{word}\" isn't a filter op; use =, !=, >, <, >=, <=, between, contains, not_contains, starts_with, ends_with, is_true, is_false, is_null, is_not_null")))?;
        let text = |k: &str| match f.get(k) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(v) => v.to_string(),
        };
        out.push(AgentFilter { column, op, value: text("value"), value2: text("value2") });
    }
    Ok(Some((out, args.get("any").and_then(Value::as_bool).unwrap_or(false))))
}

pub(super) fn sorts_arg(args: &Value) -> Result<Option<Vec<(String, bool)>>, AgentError> {
    let Some(list) = args.get("sort") else { return Ok(None) };
    let list = list.as_array().ok_or_else(|| bad_args("sort", "\"sort\" is a list of {column, desc}"))?;
    list.iter()
        .map(|s| {
            sort_entry_keys(s)?;
            let column = s.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("sort", "each sort needs \"column\""))?.to_string();
            Ok((column, s.get("desc").and_then(Value::as_bool).unwrap_or(false)))
        })
        .collect::<Result<Vec<_>, AgentError>>()
        .map(Some)
}

/// A sort entry has only `column` and `desc`. Any other key (the tester's
/// `direction: "desc"`) is refused naming it, before anything runs: a dropped
/// `desc` would come back sorted the wrong way round with no sign of it.
fn sort_entry_keys(entry: &Value) -> Result<(), AgentError> {
    let Some(given) = entry.as_object() else { return Err(bad_args("sort", "each sort is an object {column, desc}")) };
    let unknown: Vec<&String> = given.keys().filter(|k| !matches!(k.as_str(), "column" | "desc")).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let names = unknown.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    let meant: Vec<String> = unknown
        .iter()
        .filter(|k| {
            let key: String = k.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
            matches!(key.as_str(), "direction" | "dir" | "order" | "descending" | "reverse" | "sortorder")
        })
        .map(|k| format!("\"{k}\" probably meant \"desc\" (true for largest first, false or left out for smallest first)"))
        .collect();
    let mut message = if unknown.len() == 1 { format!("A sort entry has no key {names}.") } else { format!("A sort entry has no keys {names}.") };
    if !meant.is_empty() {
        message.push_str(&format!(" {}.", meant.join("; ")));
    }
    message.push_str(" A sort entry is {column, desc}. Nothing was run: no query was sent and the table is unchanged.");
    Err(bad_args("sort", message))
}

/// `limit`: absent (keep the tab's), null (no limit), or a row count.
pub(super) fn limit_arg(args: &Value) -> Result<Option<Option<usize>>, AgentError> {
    Ok(match args.get("limit") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(v.as_u64().ok_or_else(|| bad_args("limit", "\"limit\" is a row count, or null for no limit"))? as usize)),
    })
}

/// `max_rows`: rows to return (default 50, at most 1000).
pub(super) fn max_rows(args: &Value) -> usize {
    args.get("max_rows").and_then(Value::as_u64).map_or(ROWS, |n| n as usize).min(1000)
}

/// `table_mark`'s rows (none clears the marks).
pub(super) fn rows_arg(args: &Value) -> Result<Vec<Named<'_>>, AgentError> {
    let wrong = || bad_args("rows", "\"rows\" holds 0-based shown row numbers or {\"key\": {column: value}} (added rows can't be marked)");
    match args.get("rows") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                Value::Object(o) => o.get("key").and_then(Value::as_object).map(Named::Key).ok_or_else(wrong),
                v => v.as_u64().map(|n| Named::Number(n as usize)).ok_or_else(wrong),
            })
            .collect(),
        Some(_) => Err(bad_args("rows", "\"rows\" is a list of row numbers or keys")),
    }
}

/// How `table_mark` names a row.
#[derive(Debug)]
pub(super) enum Named<'a> {
    Number(usize),
    Key(&'a serde_json::Map<String, Value>),
}

/// The shown row with `key`, which must give every key column.
pub(super) fn row_by_key(field: &str, key: &serde_json::Map<String, Value>, shown: &TableRows) -> Result<usize, AgentError> {
    let wanted: Vec<(usize, Option<String>)> = shown
        .keys
        .iter()
        .map(|k| {
            let given = key.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).ok_or_else(|| bad_args(field, format!("\"key\" needs every key column: {}", shown.keys.join(", "))))?;
            let column = shown.columns.iter().position(|c| c.eq_ignore_ascii_case(k)).ok_or_else(|| bad_args(field, format!("no column {k} in the table")))?;
            Ok((column, value_of(given.1)))
        })
        .collect::<Result<_, AgentError>>()?;
    shown
        .rows
        .iter()
        .position(|r| wanted.iter().all(|(i, v)| r.get(*i) == Some(v)))
        .ok_or_else(|| bad_args(field, "not among the rows shown: filter for it first"))
}

/// The real argument an unknown name probably meant, if it is a near miss.
fn table_query_near_miss(name: &str) -> Option<&'static str> {
    let key: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    Some(match key.as_str() {
        "where" | "filter" | "filters" | "whereclause" |"condition" | "conditions" | "criteria" => "filters",
        "orderby" | "order" | "sortby" | "sorts" | "sorting" | "ordering" => "sort",
        "limits" | "rowlimit" | "limitrows" | "limitto" | "top" | "rows" | "numrows" | "maxlimit" => "limit",
        "maxrows" | "pagesize" | "maxresults" | "returnrows" => "max_rows",
        "or" | "anyof" | "matchany" | "joinor" => "any",
        "tab" | "table" | "tabid" | "handle" => "file",
        _ => return None,
    })
}

/// An argument that isn't one of `table_query`'s answers `bad_args` naming
/// it and the valid ones, before anything runs: a dropped filter must never
/// come back as unfiltered rows that look filtered.
pub(super) fn table_query_unknown_args(args: &Value) -> Result<(), AgentError> {
    let Some(given) = args.as_object() else { return Ok(()) };
    let valid: Vec<String> = super::super::unknown_args::document_waits(tool_list())
        .iter()
        .find(|t| t["name"] == "table_query")
        .and_then(|t| t.pointer("/inputSchema/properties").and_then(Value::as_object).map(|p| p.keys().cloned().collect()))
        .unwrap_or_default();
    // Keys starting with "_" are Jnana's own (code steps, requests), never the agent's.
    let unknown: Vec<&String> = given.keys().filter(|k| !k.starts_with('_') && !valid.contains(k)).collect();
    let Some(first) = unknown.first() else { return Ok(()) };
    let names = unknown.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    let mut message = if unknown.len() == 1 {
        format!("table_query has no argument {names}.")
    } else {
        format!("table_query has no arguments {names}.")
    };
    let meant: Vec<String> = unknown.iter().filter_map(|k| table_query_near_miss(k).map(|real| format!("\"{k}\" probably meant \"{real}\""))).collect();
    if !meant.is_empty() {
        message.push_str(&format!(" {}.", meant.join("; ")));
    }
    message.push_str(&format!(" Valid arguments: {}. Nothing was run: no query was sent and the table is unchanged.", valid.join(", ")));
    Err(bad_args(first, message))
}

/// The keys of shown rows `rows`, as the server has them.
pub(super) fn keys_of_rows(tab: &Entity<QueryTab>, rows: &[usize], cx: &App) -> Vec<RowKey> {
    let Some(shown) = tab.read(cx).results_controls().read(cx).agent_rows(usize::MAX, cx) else { return Vec::new() };
    rows.iter().filter_map(|&row| key_at(&shown, row)).collect()
}

/// The key of shown row `row`.
fn key_at(shown: &TableRows, row: usize) -> Option<RowKey> {
    let values = shown.rows.get(row)?;
    Some(shown.keys.iter().filter_map(|k| shown.columns.iter().position(|c| c.eq_ignore_ascii_case(k)).map(|i| (shown.columns[i].clone(), values[i].clone()))).collect())
}

/// A row a call names, held by what stays the same when the table query runs
/// again: its key, or an added row's number.
enum RowRef {
    Key(RowKey),
    New(usize),
    /// No key to hold it by (past the rows shown): left to the plan to refuse.
    Number(usize),
}

fn row_ref(shown: &TableRows, row: usize) -> RowRef {
    if let Some((_, id)) = shown.added.iter().find(|(at, _)| *at == row) {
        return RowRef::New(*id);
    }
    match key_at(shown, row).filter(|k| !k.is_empty()) {
        Some(key) => RowRef::Key(key),
        None => RowRef::Number(row),
    }
}

/// A JSON value as the grid holds it: text, or NULL.
fn value_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        v => Some(v.to_string()),
    }
}

/// The list `args` holds under `name`; empty when it is left out.
fn list_arg<'a>(args: &'a Value, name: &str) -> Result<&'a [Value], AgentError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(list)) => Ok(list),
        Some(_) => Err(bad_args(name, format!("\"{name}\" is a list"))),
    }
}

/// The change ids of `undo` ("c3").
pub(super) fn undo_arg(args: &Value) -> Result<Vec<u32>, AgentError> {
    let mut ids = Vec::new();
    for id in list_arg(args, "undo")? {
        let id = id.as_str().and_then(|s| s.trim().strip_prefix('c')).and_then(|s| s.parse().ok()).ok_or_else(|| bad_args("undo", "\"undo\" holds your change ids, \"c3\""))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// The number in "new3".
fn new_number(name: &str) -> Option<usize> {
    name.trim().strip_prefix("new")?.parse().ok()
}

/// What a `table_edit` call asks for.
pub(super) struct Asked {
    pub(super) edit: AgentEdit,
    /// The shown rows it names, for the tab's version.
    pub(super) rows: Vec<usize>,
    /// Some are named by number, which a new query would move.
    pub(super) by_number: bool,
    /// Each row `edit` names by number, as it was when the call came.
    named: Vec<(usize, RowRef)>,
}

impl Asked {
    /// The call's changes on the rows as they are now: each row is found
    /// again, never taken from its old place.
    pub(super) fn now(&self, tab: &Entity<QueryTab>, cx: &App) -> Result<AgentEdit, AgentError> {
        let c = tab.read(cx).results_controls().read(cx);
        let shown = c.agent_rows(usize::MAX, cx).ok_or_else(|| bad_args("cells", "the tab shows no rows yet"))?;
        let gone = || err(Code::TabChanged, "A row this call names is no longer among the rows shown: nothing was run.").hint("read the rows with table_read, filtering for it if needed, and name it by key");
        let at = |row: usize| -> Result<usize, AgentError> {
            match self.named.iter().find(|(r, _)| *r == row).map(|(_, r)| r) {
                Some(RowRef::Key(key)) => (0..shown.rows.len()).find(|&n| key_at(&shown, n).as_ref() == Some(key)).ok_or_else(gone),
                Some(RowRef::New(id)) => c.agent_new_row(*id, cx).ok_or_else(gone),
                Some(RowRef::Number(_)) | None => Ok(row),
            }
        };
        let mut edit = self.edit.clone();
        for cell in &mut edit.cells {
            cell.row = at(cell.row)?;
        }
        for row in &mut edit.delete {
            *row = at(*row)?;
        }
        Ok(edit)
    }
}

/// `table_edit`'s cells, added rows and deleted rows; each row named by its
/// number, "new3" or its key.
pub(super) fn edit_arg(args: &Value, tab: &Entity<QueryTab>, cx: &App) -> Result<Asked, AgentError> {
    let (cells, add, delete) = (list_arg(args, "cells")?, list_arg(args, "add")?, list_arg(args, "delete")?);
    if cells.is_empty() && add.is_empty() && delete.is_empty() {
        return Err(bad_args("cells", "give \"cells\" ({row or key, column, value}), \"add\" ({column: value} rows), \"delete\" (rows or keys) or \"undo\" (change ids)"));
    }
    let controls = tab.read(cx).results_controls().read(cx);
    let shown = controls.agent_rows(usize::MAX, cx).ok_or_else(|| bad_args("cells", "the tab shows no rows yet"))?;
    let mut by_number = false;
    // A row named by number, by "new3" or by {column: value} of its key.
    let mut row_of = |field: &str, row: Option<&Value>, key: Option<&Value>| -> Result<usize, AgentError> {
        if let Some(n) = row.and_then(Value::as_u64) {
            by_number = true;
            return Ok(n as usize);
        }
        if let Some(name) = row.and_then(Value::as_str) {
            let id = new_number(name).ok_or_else(|| bad_args(field, format!("\"{name}\" names no row: give a shown row's number, new3 for an added one, or its key")))?;
            return controls.agent_new_row(id, cx).ok_or_else(|| bad_args(field, format!("there is no added row {name} in this tab")));
        }
        let key = key.and_then(Value::as_object).filter(|k| !k.is_empty()).ok_or_else(|| bad_args(field, "each needs \"row\" or \"key\""))?;
        row_by_key(field, key, &shown)
    };
    let mut edit = AgentEdit::default();
    let mut rows = Vec::new();
    for cell in cells {
        let name = cell.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("cells", "each cell needs \"column\""))?;
        let value = cell.get("value").ok_or_else(|| bad_args("cells", "each cell needs \"value\" (null for NULL)"))?;
        let row = row_of("cells", cell.get("row"), cell.get("key"))?;
        rows.push(row);
        edit.cells.push(AgentCell { row, column: name.to_string(), value: value_of(value) });
    }
    for given in delete {
        let row = match given {
            Value::Object(o) => row_of("delete", o.get("row"), o.get("key"))?,
            other => row_of("delete", Some(other), None)?,
        };
        rows.push(row);
        edit.delete.push(row);
    }
    for new in add {
        let new = new.as_object().ok_or_else(|| bad_args("add", "each row of \"add\" is {column: value}"))?;
        edit.add.push(new.iter().map(|(c, v)| (c.clone(), value_of(v))).collect());
    }
    let named = rows.iter().map(|&row| (row, row_ref(&shown, row))).collect();
    Ok(Asked { edit, rows, by_number, named })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Phase 14d: each argument check is `bad_args` naming its argument.
    #[test]
    fn table_arguments_refuse_with_bad_args() {
        let cases = [
            (filters_arg(&json!({ "filters": "status = 1" })).err(), "filters"),
            (filters_arg(&json!({ "filters": [{ "op": "=" }] })).err(), "filters"),
            (filters_arg(&json!({ "filters": [{ "column": "a", "op": "like" }] })).err(), "filters"),
            (sorts_arg(&json!({ "sort": {} })).err(), "sort"),
            (sorts_arg(&json!({ "sort": [{ "desc": true }] })).err(), "sort"),
            (sorts_arg(&json!({ "sort": [{ "column": "total", "direction": "desc" }] })).err(), "sort"),
            (sorts_arg(&json!({ "sort": ["total"] })).err(), "sort"),
            (limit_arg(&json!({ "limit": "ten" })).err(), "limit"),
            (rows_arg(&json!({ "rows": 3 })).err(), "rows"),
            (rows_arg(&json!({ "rows": [-1] })).err(), "rows"),
        ];
        for (e, arg) in cases {
            let e = e.unwrap_or_else(|| panic!("{arg} should be refused"));
            assert_eq!(e.code, Code::BadArgs, "{e}");
            assert_eq!(e.hint, Some(format!("argument: {arg}")));
        }
        assert_eq!(limit_arg(&json!({ "limit": null })).unwrap(), Some(None));
        assert_eq!(limit_arg(&json!({})).unwrap(), None);
        let given = json!({ "rows": [0, { "key": { "id": 2 } }] });
        assert!(matches!(rows_arg(&given).unwrap().as_slice(), [Named::Number(0), Named::Key(key)] if key.contains_key("id")));
        assert!(filters_arg(&json!({ "filters": [{ "column": "a", "op": "=", "value": 1 }] })).unwrap().is_some());
    }

    /// A sort entry with a key other than column and desc (the tester's
    /// `direction`) is refused naming it and the key it probably meant, so a
    /// dropped `desc` never comes back as the smallest rows under a "largest" note.
    #[test]
    fn a_sort_entry_with_an_unknown_key_is_refused_not_ignored() {
        let e = sorts_arg(&json!({ "sort": [{ "column": "total", "direction": "desc" }] })).unwrap_err();
        // The error is a JSON answer: read its message, where the quotes are not escaped.
        let said = serde_json::from_str::<serde_json::Value>(&e.to_string()).expect("a JSON answer")["message"].as_str().expect("a message").to_string();
        for want in ["no key \"direction\"", "probably meant \"desc\"", "{column, desc}", "Nothing was run"] {
            assert!(said.contains(want), "{want:?} in {said:?}");
        }
        assert_eq!(sorts_arg(&json!({ "sort": [{ "column": "total", "desc": true }] })).unwrap(), Some(vec![("total".to_string(), true)]));
    }

    /// An argument that isn't table_query's (the tester's where and order_by)
    /// answers bad_args naming it, the valid ones and that nothing ran, before
    /// any tab is touched; valid arguments pass.
    #[test]
    fn table_query_refuses_unknown_arguments() {
        let e = table_query_unknown_args(&json!({ "file": "orders", "where": "status = 1", "order_by": "id" })).unwrap_err();
        assert_eq!(e.code, Code::BadArgs);
        assert_eq!(e.hint.as_deref(), Some("argument: where"));
        for want in [
            "table_query has no arguments \"where\", \"order_by\".",
            "\"where\" probably meant \"filters\"",
            "\"order_by\" probably meant \"sort\"",
            "Valid arguments: ",
            "filters",
            "Nothing was run: no query was sent and the table is unchanged.",
        ] {
            assert!(e.message.contains(want), "{want}: {}", e.message);
        }
        let one = table_query_unknown_args(&json!({ "file": "orders", "colour": "red" })).unwrap_err();
        assert!(one.message.starts_with("table_query has no argument \"colour\"."), "{}", one.message);
        assert!(!one.message.contains("probably meant"), "{}", one.message);
        // Every valid argument, and Jnana's own underscore keys, pass.
        let valid = json!({ "file": "orders", "filters": [], "any": true, "sort": [], "limit": null, "max_rows": 5, "reason": "x", "_code_step": {} });
        assert!(table_query_unknown_args(&valid).is_ok());
        assert!(table_query_unknown_args(&json!({ "file": "orders" })).is_ok());
    }
}
