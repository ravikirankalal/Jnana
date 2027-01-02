//! The shape of each tool's answer, declared once: what
//! `codemode.describe` shows as the function's return type, and what the
//! headless tests hold real answers to, so the two can't drift apart. Table
//! tools are declared whole (no other field); the rest name their main
//! fields. A call that did nothing throws instead (`code::did_nothing`).
//!
//! Not here: the arguments (each tool's `inputSchema`), how code prints the
//! types (`jnana_codemode`).

use serde_json::{Map, Value, json};

/// Fields any answer may carry about its tab and how it got here.
const EVERY: [&str; 18] = [
    "terminator_added",
    "now",
    "since_last_call",
    "earlier_not_listed",
    "opened_terminal",
    "reopened",
    "connection_state",
    "transaction",
    "held_ms",
    "held_for",
    "connection_merged",
    "app_state",
    "resumed",
    "renamed",
    "released",
    "transaction_lost",
    "always_allow_changed",
    "access_changed",
];

fn object(required: &[(&str, Value)], optional: &[(&str, Value)]) -> Value {
    let mut properties = Map::new();
    for (name, schema) in required.iter().chain(optional) {
        properties.insert((*name).to_string(), schema.clone());
    }
    let required: Vec<&str> = required.iter().map(|(n, _)| *n).collect();
    json!({ "type": "object", "properties": properties, "required": required })
}

/// An object holding these fields and no others (and [`EVERY`]'s).
fn exact(required: &[(&str, Value)], optional: &[(&str, Value)]) -> Value {
    let mut schema = object(required, optional);
    schema["additionalProperties"] = json!(false);
    for name in EVERY {
        schema["properties"][name] = json!({});
    }
    schema
}

fn list(items: Value) -> Value {
    json!({ "type": "array", "items": items })
}

fn words(values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values })
}

/// `what` said of a field.
fn said(mut schema: Value, what: &str) -> Value {
    schema["description"] = json!(what);
    schema
}

/// A result's rows typed (`tools::rows_json`), on a block and on a
/// `run_file` statement.
fn typed_rows() -> [(&'static str, Value); 7] {
    let cell = json!({ "type": ["string", "number", "integer", "boolean", "null"] });
    [
        ("columns", said(list(json!({ "type": "string" })), "The keys of each row; a repeated name has _2.")),
        ("types", list(json!({ "type": "string" }))),
        ("rows", said(list(json!({ "type": "object", "additionalProperties": cell })), "By column. A number or boolean only where every value of the column is exact as one (decimals, big integers, dates are strings).")),
        ("row_count", json!({ "type": ["integer", "null"] })),
        ("rows_truncated", json!({ "type": "boolean" })),
        ("rows_note", said(json!({ "type": "string" }), "How to get the rows that aren't here.")),
        ("values_not_shown", json!({ "type": "string" })),
    ]
}

/// A terminal block (`tools::block_json`).
fn block() -> Value {
    let string = json!({ "type": "string" });
    let text = json!({ "type": ["string", "null"] });
    let int = json!({ "type": "integer" });
    let maybe_int = json!({ "type": ["integer", "null"] });
    let boolean = json!({ "type": "boolean" });
    let error = object(
        &[("code", said(string.clone(), "db_error, refused, cancelled, declined or incomplete.")), ("message", text.clone())],
        &[
            ("sqlstate", string.clone()),
            ("db_code", string.clone()),
            ("detail", string.clone()),
            ("db_hint", string.clone()),
            ("hint", string.clone()),
            ("position", object(&[("line", int.clone()), ("column", int.clone())], &[])),
            ("cancelled_by", string.clone()),
        ],
    );
    let mut error_or_none = error;
    error_or_none["type"] = json!(["object", "null"]);
    let mut optional = vec![
        ("name", text.clone()),
        ("named_by", text.clone()),
        ("by", string.clone()),
        ("reason", text.clone()),
        ("step", maybe_int.clone()),
        ("truncated", boolean.clone()),
        ("lines", int.clone()),
        ("output_note", text.clone()),
        ("error", error_or_none),
        ("statements", list(string.clone())),
        ("elapsed_ms", int.clone()),
        ("server_ms", maybe_int.clone()),
        ("rows_changed", said(maybe_int, "Rows a write changed, whether or not committed.")),
        ("next", string.clone()),
    ];
    optional.extend(typed_rows());
    object(
        &[("block", int), ("input", string.clone()), ("status", said(string.clone(), "ok, error, refused, cancelled, running, declined or incomplete.")), ("output", said(string, "The terminal's text, long values cut; read `rows` for values."))],
        &optional,
    )
}

/// One statement of a `run_file` answer.
fn file_statement() -> Value {
    let string = json!({ "type": "string" });
    let text = json!({ "type": ["string", "null"] });
    let maybe_int = json!({ "type": ["integer", "null"] });
    let error = object(
        &[],
        &[("code", string.clone()), ("message", string.clone()), ("position", json!({ "type": "object", "additionalProperties": { "type": ["integer", "boolean", "string", "null"] } }))],
    );
    let mut optional = vec![
        ("statement", maybe_int.clone()),
        ("name", text.clone()),
        ("rows_changed", maybe_int.clone()),
        ("message", text),
        ("elapsed_ms", json!({ "type": "integer" })),
        ("error", error),
    ];
    // A CALL's later result sets, each typed as the first is.
    let mut result = object(&[], &[("more_results", list(object(&[], &typed_rows())))]);
    result["type"] = json!(["object", "null"]);
    optional.push(("result", result));
    optional.extend(typed_rows());
    object(&[("sql", string.clone()), ("status", said(string, "done, failed, running, queued, waiting_for_connection, cancelled or unknown."))], &optional)
}

/// The declared answer of `tool`, when it has one.
pub(super) fn schema(tool: &str) -> Option<Value> {
    let any = json!({});
    let string = json!({ "type": "string" });
    let text = json!({ "type": ["string", "null"] });
    let int = json!({ "type": "integer" });
    let maybe_int = json!({ "type": ["integer", "null"] });
    let boolean = json!({ "type": "boolean" });
    let strings = list(string.clone());
    let ints = list(int.clone());
    let row = json!({ "type": ["integer", "string", "null"] });
    let pending = list(exact(
        &[
            ("id", string.clone()),
            ("kind", words(&["update", "delete", "insert"])),
            ("row", row),
            ("column", text.clone()),
            ("old", text.clone()),
            ("new", text.clone()),
            ("by", string.clone()),
            ("state", words(&["ran", "running", "not_run"])),
        ],
        // A change whose row the table query no longer returns: no number,
        // its key.
        &[("added", string.clone()), ("key", any.clone()), ("in_results", boolean.clone())],
    ));
    // Key values are text or null.
    let keyed = json!({ "type": "object", "additionalProperties": { "type": ["string", "null"] } });
    let listed = list(exact(&[("key", keyed.clone()), ("by", string.clone())], &[("row", int.clone()), ("in_results", boolean.clone())]));
    // What a table tab is told as: only the version is always there.
    let tab_state = exact(
        &[("state_version", string.clone())],
        &[
            ("table", string.clone()),
            ("trail", strings.clone()),
            ("trail_at", int.clone()),
            ("held_by", string.clone()),
            ("production", boolean.clone()),
            ("edit_mode", boolean.clone()),
            ("uncommitted", object(&[("rows", listed.clone())], &[("update", any.clone()), ("delete", any.clone()), ("insert", any.clone()), ("more", int.clone())])),
            ("not_run", object(&[("count", int.clone()), ("rows", listed)], &[("because", words(&["failed", "idle", "disconnected", "deadlock", "commit_unknown"])), ("more", int.clone())])),
            ("running", words(&["edit", "query", "load"])),
            ("typing", exact(&[("key", any.clone()), ("column", string.clone())], &[])),
            ("committed_shown", exact(&[], &[("changed", int.clone()), ("deleted", int.clone())])),
            ("query", any.clone()),
        ],
    );
    let transaction = exact(
        &[("open", boolean.clone())],
        &[("status", words(&["open"])), ("changes", any.clone()), ("waits_for_user", boolean.clone()), ("next", words(&["table_commit", "wait_transaction"])), ("rollback_in_s", int.clone()), ("since", string.clone()), ("note", string.clone())],
    );
    // A row's update holds `before` and `after`, a delete `before`, an insert
    // `after` and its "new3"; its key and row are null when not known.
    let changed = list(exact(
        &[("id", string.clone()), ("kind", words(&["update", "delete", "insert"])), ("row", maybe_int.clone()), ("key", any.clone())],
        &[("before", any.clone()), ("after", any.clone()), ("added", string.clone()), ("in_results", boolean.clone())],
    ));
    let after_save = exact(
        &[],
        &[
            ("message", string.clone()),
            ("no_longer_match", ints.clone()),
            ("may_be_out_of_order", ints.clone()),
            ("not_found", ints.clone()),
            ("shows_typed_values", ints.clone()),
            ("cannot_edit", ints.clone()),
        ],
    );
    // table_read's rows: values are all text ("3", "true") or null.
    let rows = [
        ("rows", list(list(text.clone()))),
        ("returned", int.clone()),
        ("shown", int.clone()),
    ];
    let paging = [
        ("sql", text.clone()),
        // The query line's newer query, when the rows aren't of it.
        ("not_run_query", text.clone()),
        ("columns", strings.clone()),
        ("types", strings.clone()),
        ("keys", strings.clone()),
        ("not_null", list(boolean.clone())),
        ("offset", int.clone()),
        ("uncommitted", list(boolean.clone())),
        ("added", any.clone()),
        ("empty", text.clone()),
        ("uncommitted_changes", pending.clone()),
        ("tab_state", tab_state.clone()),
        ("transaction", transaction.clone()),
        ("more_in_tab", boolean.clone()),
        ("next_offset", int.clone()),
        ("limit", maybe_int.clone()),
        ("limit_reached", boolean.clone()),
        ("more_on_server", boolean.clone()),
        ("still_loading", boolean.clone()),
        ("stopped_early", boolean.clone()),
        ("rows_match_sql", boolean.clone()),
        ("after_edit", after_save),
        ("last_end", any.clone()),
        ("note", string.clone()),
        ("step", int.clone()),
    ];
    let step = ("step", int.clone());
    let status = ("status", string.clone());
    let message = ("message", string.clone());
    let file = [("handle", text.clone()), ("file", int.clone()), ("path", text.clone())];
    Some(match tool {
        "table_read" => exact(&rows, &[&paging[..], &[("connection_status", string.clone())]].concat()),
        // Also while its query still runs, or failed: then no rows.
        "table_query" => exact(&[], &[&rows[..], &paging[..], &[("status", words(&["running", "failed", "not_run"])), message]].concat()),
        "table_mark" => exact(&[step, ("marked", int.clone())], &[("tab_state", tab_state.clone()), ("transaction", transaction.clone())]),
        // Not connected answers as any call does, so only the status is
        // always there.
        // Catalog reads: always the connection they were of, and the step
        // the user sees them as.
        "describe" => object(
            &[("connection", string.clone()), ("step", int.clone())],
            &[("schema", string.clone()), ("name", string.clone()), ("kind", string.clone()), ("row_estimate", any.clone()), ("size_bytes", any.clone()), ("columns", any.clone()), ("indexes", any.clone()), ("constraints", any.clone()), ("objects", list(any.clone()))],
        ),
        "search_objects" => object(&[("connection", string.clone()), ("step", int.clone()), ("found", int.clone()), ("objects", list(any.clone())), ("truncated", boolean.clone())], &[]),
        "search_columns" => object(&[("connection", string.clone()), ("step", int.clone()), ("found", int.clone()), ("schema", string.clone()), ("columns", list(any.clone())), ("partial", boolean.clone())], &[]),
        "relations" => object(&[("connection", string.clone()), ("step", int.clone()), ("object", string.clone()), ("depth", int.clone()), ("references", list(any.clone())), ("referenced_by", list(any.clone()))], &[]),
        "table_edit" => object(
            &[("status", words(&["ran", "declined", "cancelled", "no_answer", "failed", "not_run", "not_connected", "reconnecting", "pending"]))],
            // With async: true, first the request's id.
            &[step, message, ("request", string.clone()), ("hint", string.clone()), ("by", words(&["always_allow"])), ("transaction", transaction.clone()), ("tab_state", tab_state.clone()), ("changes", changed), ("failed", any.clone()), ("rolled_back", boolean.clone()), ("undone", pending), ("undid", strings.clone()), ("not_run", list(any.clone()))],
        ),
        "table_commit" | "table_rollback" => object(
            &[("status", words(&["committed", "rolled_back", "commit_failed", "unknown", "not_run"]))],
            &[step, message, ("transaction", transaction), ("tab_state", tab_state.clone()), ("rolled_back", boolean.clone()), ("waits_for_user", boolean.clone()), ("next", string.clone())],
        ),
        "open_table" => exact(
            &[step, ("handle", text.clone()), ("file", int.clone()), ("table", string.clone()), ("rows", maybe_int.clone()), ("tab_state", tab_state)],
            &[("truncated", boolean.clone()), ("columns", strings.clone()), message],
        ),
        "open_file" => object(&file, &[step, ("title", string.clone()), ("created", boolean.clone()), ("lines", int.clone()), ("statements", int.clone()), ("text", string.clone()), ("version", any.clone()), ("queries", list(any.clone()))]),
        "read_file" => object(&[("text", string.clone()), ("version", any.clone())], &[("path", text.clone()), ("queries", list(any.clone())), ("yours", boolean.clone()), ("changed_since", any.clone()), ("user_typing", boolean.clone()), ("unsaved", boolean.clone())]),
        "edit_file" => object(&[step, ("version", any.clone())], &[("written", string.clone()), ("removed", any.clone()), ("added", int.clone()), ("names", any.clone()), ("naming", any.clone())]),
        "save_file" => object(&[], &[step, status, message, ("path", text.clone()), ("note", string.clone())]),
        "run_file" => object(&[], &[status, step, message, ("statements", list(file_statement())), ("not_run", list(any.clone())), ("failed", int.clone()), ("error", any.clone()), ("names", list(text.clone()))]),
        "release_file" => object(&[], &[step, status, message]),
        "delete_file" => object(&[status], &[step, ("path", text.clone()), ("error", any.clone())]),
        "move_file" | "rename_file" => object(&[step, status, ("from", string.clone()), ("to", string.clone())], &[("path", text.clone()), ("handle", text.clone()), ("file", int.clone()), ("created_folder", boolean.clone())]),
        "list_connections" => object(&[("connections", list(any.clone()))], &[]),
        "list_tabs" => object(&[("terminals", list(any.clone())), ("files", list(any.clone()))], &[("session", any.clone())]),
        "recent_runs" => object(&[("runs", list(any.clone()))], &[("note", string.clone())]),
        "open_terminal" => object(&[], &[status, message, step, ("handle", text.clone()), ("terminal", any.clone()), ("connected", boolean.clone()), ("blocks", list(block())), ("waited_ms", int.clone())]),
        "read_terminal" => object(&[("terminal", any.clone()), ("blocks", list(block()))], &[("connected", boolean.clone()), ("running", boolean.clone()), ("prompt", string.clone()), ("handle", text.clone())]),
        // A file written, not rows: they are in the file.
        "export" => object(
            &[],
            &[status, step, message, ("running", boolean.clone()), ("path", text.clone()), ("written", boolean.clone()), ("exported_rows", maybe_int.clone()), ("bytes", maybe_int.clone()), ("block", maybe_int.clone()), ("error", json!({ "type": "object" })), ("warning", string.clone()), ("file_transaction", any.clone())],
        ),
        // explain answers as run does: its plan is a block.
        "run" | "explain" => object(
            &[],
            &[status, message, step, ("blocks", list(block())), ("failed", int.clone()), ("timed_out", boolean.clone()), ("names", list(text.clone())), ("next", string.clone()), ("request", string.clone()), ("not_run", list(any.clone()))],
        ),
        "ask_to_run" => object(&[], &[status, step, message, ("sql", string.clone()), ("edited", boolean.clone()), ("block", any.clone()), ("request", string.clone()), ("not_run", list(any.clone()))]),
        "stop" => object(&[], &[("stopped", boolean.clone()), ("block", any.clone()), ("status", any.clone()), ("rows_changed", maybe_int.clone()), ("elapsed_ms", maybe_int.clone()), ("server_ms", maybe_int), message, ("next", string.clone()), ("cancelled_requests", strings), ("withdrawn_from_prompt", boolean)]),
        "wait_transaction" => object(&[], &[status, message, ("request", string.clone()), ("tab_state", any.clone()), ("last_end", any.clone()), ("transaction", any.clone())]),
        "close_terminal" => object(&[], &[step, status, message]),
        "rename_terminal" => object(&[step, status, ("from", string.clone()), ("to", string.clone())], &[("terminal", string.clone()), ("id", int.clone()), ("handle", text.clone())]),
        _ => return None,
    })
}

/// Why `value` is not of the shape `schema`, by its path.
#[cfg(any(test, feature = "test-support"))]
pub(super) fn mismatch(schema: &Value, value: &Value, at: &str) -> Option<String> {
    if let Some(any_of) = schema.get("anyOf").and_then(Value::as_array) {
        let fits = any_of.iter().any(|s| mismatch(s, value, at).is_none());
        return (!fits).then(|| format!("{at}: {value} fits none of its shapes"));
    }
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    let allowed: Vec<&str> = match schema.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(t)) => t.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    if !allowed.contains(&kind) {
        return Some(format!("{at}: {kind}, not {}", allowed.join(" | ")));
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array)
        && !values.contains(value)
    {
        return Some(format!("{at}: {value} is not one of its words"));
    }
    match value {
        Value::Array(items) => {
            let item = schema.get("items")?;
            items.iter().enumerate().find_map(|(i, v)| mismatch(item, v, &format!("{at}[{i}]")))
        }
        Value::Object(fields) => {
            let properties = schema.get("properties").and_then(Value::as_object);
            let missing = schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).find(|n| !fields.contains_key(*n));
            if let Some(name) = missing {
                return Some(format!("{at}.{name}: missing"));
            }
            fields.iter().find_map(|(name, v)| match properties.and_then(|p| p.get(name)) {
                Some(s) => mismatch(s, v, &format!("{at}.{name}")),
                None => (schema.get("additionalProperties") == Some(&json!(false))).then(|| format!("{at}.{name}: not declared")),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_says_what_is_wrong_with_an_answer() {
        let mark = schema("table_mark").unwrap();
        assert_eq!(mismatch(&mark, &json!({ "step": 1, "marked": 2, "transaction": {} }), "a"), None);
        assert_eq!(mismatch(&mark, &json!({ "step": 1 }), "a"), Some("a.marked: missing".into()));
        assert_eq!(mismatch(&mark, &json!({ "step": 1, "marked": 2, "rows": [] }), "a"), Some("a.rows: not declared".into()));
        let read = schema("table_read").unwrap();
        let wrong = json!({ "rows": [[3]], "returned": 1, "shown": 1 });
        assert_eq!(mismatch(&read, &wrong, "a"), Some("a.rows[0][0]: integer, not string | null".into()), "values are text");
    }
}
