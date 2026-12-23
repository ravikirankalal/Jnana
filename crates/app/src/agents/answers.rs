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
const EVERY: [&str; 12] = [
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
        &[("kind", words(&["update", "delete", "insert"])), ("row", row), ("column", text.clone()), ("old", text.clone()), ("new", text.clone()), ("by", string.clone())],
        &[],
    ));
    let outcome = ["applied", "discarded", "cancelled", "apply_failed", "apply_unknown"];
    let review = exact(
        &[("committed", json!({ "type": ["boolean", "null"] })), ("outcome", words(&outcome)), ("at", string.clone()), ("rows_written", int.clone())],
        &[("apply_error", string.clone()), ("outcome_unknown", boolean.clone())],
    );
    let after_save = exact(
        &[],
        &[
            ("message", string.clone()),
            ("no_longer_match", ints.clone()),
            ("may_be_out_of_order", ints.clone()),
            ("not_found", ints.clone()),
            ("shows_typed_values", ints.clone()),
            ("cannot_edit", ints.clone()),
            ("deleted_rows", ints.clone()),
            ("rows_moved", boolean.clone()),
            ("new_rows", list(exact(&[("was", string.clone()), ("row", maybe_int.clone()), ("key", json!({ "type": ["object", "null"] }))], &[]))),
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
        ("columns", strings.clone()),
        ("types", strings.clone()),
        ("keys", strings.clone()),
        ("not_null", list(boolean.clone())),
        ("offset", int.clone()),
        ("pending", list(boolean.clone())),
        ("empty", text.clone()),
        ("unsaved_changes", int.clone()),
        ("pending_changes", pending.clone()),
        ("last_review", json!({ "anyOf": [review.clone(), { "type": "null" }] })),
        ("more_in_tab", boolean.clone()),
        ("next_offset", int.clone()),
        ("limit", maybe_int.clone()),
        ("limit_reached", boolean.clone()),
        ("more_on_server", boolean.clone()),
        ("still_loading", boolean.clone()),
        ("stopped_early", boolean.clone()),
        ("rows_match_sql", boolean.clone()),
        ("after_save", after_save.clone()),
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
        "table_query" => exact(&[], &[&rows[..], &paging[..], &[("status", words(&["running", "failed"])), message]].concat()),
        "table_mark" => exact(&[step, ("marked", int.clone())], &[]),
        "table_edit" => exact(
            &[step, ("unsaved_changes", int.clone()), ("added", strings.clone()), ("pending_changes", pending), ("hint", string.clone())],
            &[],
        ),
        "table_review" => exact(
            &[("status", words(&[&outcome[..], &["reviewing"]].concat())), message],
            &[step, ("review", review), ("unsaved_changes", int.clone()), ("after_save", after_save), ("rows_match_sql", boolean.clone())],
        ),
        "open_table" => exact(
            &[step, ("handle", text.clone()), ("file", int.clone()), ("table", string.clone()), ("rows", maybe_int.clone())],
            &[("truncated", boolean.clone()), ("columns", strings.clone()), message],
        ),
        "open_file" => object(&file, &[step, ("title", string.clone()), ("created", boolean.clone()), ("lines", int.clone()), ("statements", int.clone()), ("text", string.clone()), ("version", any.clone()), ("queries", list(any.clone()))]),
        "read_file" => object(&[("text", string.clone()), ("version", any.clone())], &[("path", text.clone()), ("queries", list(any.clone())), ("yours", boolean.clone()), ("changed_since", any.clone()), ("user_typing", boolean.clone()), ("unsaved", boolean.clone())]),
        "edit_file" => object(&[step, ("version", any.clone())], &[("written", string.clone()), ("removed", any.clone()), ("added", int.clone()), ("names", any.clone()), ("naming", any.clone())]),
        "save_file" => object(&[], &[step, status, message, ("path", text.clone()), ("note", string.clone())]),
        "run_file" => object(&[], &[status, step, message, ("statements", list(any.clone())), ("not_run", list(any.clone())), ("failed", int.clone()), ("error", any.clone()), ("names", list(any.clone()))]),
        "release_file" => object(&[], &[step, status, message]),
        "delete_file" => object(&[status], &[step, ("path", text.clone()), ("error", any.clone())]),
        "move_file" | "rename_file" => object(&[step, status, ("from", string.clone()), ("to", string.clone())], &[("path", text.clone()), ("handle", text.clone()), ("file", int.clone()), ("created_folder", boolean.clone())]),
        "list_connections" => object(&[("connections", list(any.clone()))], &[]),
        "list_tabs" => object(&[("terminals", list(any.clone())), ("files", list(any.clone()))], &[("session", any.clone())]),
        "recent_runs" => object(&[("runs", list(any.clone()))], &[("note", string.clone())]),
        "open_terminal" => object(&[], &[status, message, step, ("handle", text.clone()), ("terminal", any.clone()), ("connected", boolean.clone()), ("blocks", list(any.clone())), ("waited_ms", int.clone())]),
        "read_terminal" => object(&[("terminal", any.clone()), ("blocks", list(any.clone()))], &[("connected", boolean.clone()), ("running", boolean.clone()), ("prompt", string.clone()), ("handle", text.clone())]),
        "run" => object(
            &[],
            &[status, message, step, ("blocks", list(any.clone())), ("failed", int.clone()), ("timed_out", boolean.clone()), ("names", list(any.clone())), ("next", string.clone()), ("request", string.clone()), ("not_run", list(any.clone()))],
        ),
        "ask_to_run" => object(&[], &[status, step, message, ("sql", string.clone()), ("edited", boolean.clone()), ("block", any.clone()), ("request", string.clone()), ("not_run", list(any.clone()))]),
        "stop" => object(&[], &[("stopped", boolean.clone()), ("block", any.clone()), ("status", any.clone()), ("rows_changed", maybe_int.clone()), ("elapsed_ms", maybe_int.clone()), ("server_ms", maybe_int), message, ("next", string.clone()), ("cancelled_requests", strings), ("withdrawn_from_prompt", boolean)]),
        "wait_transaction" => object(&[], &[status, message, ("request", string.clone())]),
        "close_terminal" => object(&[], &[step, status, message]),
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
