//! The arguments every tool is held to: one its schema doesn't name is
//! refused by name before anything runs (one dropped without a word made a
//! call do something else than asked), and every tool that can be held names
//! `wait_ms`.
//!
//! Not here: what each argument's value must be (the tools), `table_query`'s
//! own refusal with its near misses (`table_tools`).

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Value, json};

use super::errors::{AgentError, bad_args};

/// Arguments the dispatcher itself reads on any tool (code mode gives every
/// step its `reason`), and ones removed whose own answer says so. Keys
/// starting with "_" are Jnana's ([`refuse_own_keys`]).
const ANY_TOOL: [&str; 8] = ["reason", "async", "wait_ms", "wait_s", "preview_ms", "approval_wait_ms", "autocommit", "dry_run"];

fn schemas() -> &'static HashMap<String, Vec<String>> {
    static SCHEMAS: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    SCHEMAS.get_or_init(|| {
        super::tools::tool_list()
            .iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?.to_string();
                let properties = t.pointer("/inputSchema/properties").and_then(Value::as_object);
                Some((name, properties.map(|p| p.keys().cloned().collect()).unwrap_or_default()))
            })
            .collect()
    })
}

/// Names `wait_ms` in the schema of every tool that can be held while the
/// user decides (one that already says what its wait is keeps its words).
pub(super) fn document_waits(mut tools: Vec<Value>) -> Vec<Value> {
    for t in &mut tools {
        let held = t.get("name").and_then(Value::as_str).is_some_and(super::hold::holds);
        if held
            && let Some(properties) = t.pointer_mut("/inputSchema/properties").and_then(Value::as_object_mut)
            && !properties.contains_key("wait_ms")
        {
            properties.insert("wait_ms".into(), json!({ "type": "integer", "description": "If the user is deciding: how long to hold (default 120000)." }));
        }
    }
    tools
}

/// Keys starting with "_" are what Jnana itself says of a call (the run and
/// step it is part of, the request it answers): one the agent sends is
/// refused, a batch's steps' too. Asked once, where an agent's call comes in.
pub(super) fn refuse_own_keys(args: &Value) -> Result<(), AgentError> {
    let own = |v: &Value| v.as_object().and_then(|o| o.keys().find(|k| k.starts_with('_')).cloned());
    let steps = args.get("steps").and_then(Value::as_array).into_iter().flatten().filter_map(|s| s.get("args"));
    match own(args).or_else(|| steps.filter_map(own).next()) {
        Some(key) => Err(bad_args(&key, format!("\"{key}\" is not an argument of any tool: names starting with _ are Jnana's own. Nothing was run."))),
        None => Ok(()),
    }
}

pub(super) fn refuse_unknown(tool: &str, args: &Value) -> Result<(), AgentError> {
    let (Some(valid), Some(given)) = (schemas().get(tool), args.as_object()) else { return Ok(()) };
    // Its own refusal says what was probably meant.
    if tool == "table_query" {
        return Ok(());
    }
    let unknown: Vec<&String> = given
        .keys()
        .filter(|k| !k.starts_with('_') && !valid.contains(k) && !ANY_TOOL.contains(&k.as_str()))
        // `wait` and `stop` take a code run too.
        .filter(|k| !(matches!(tool, "wait" | "stop") && k.as_str() == "run"))
        // Removed: wait_transaction says what to send instead.
        .filter(|k| !(tool == "wait_transaction" && k.as_str() == "rollback"))
        .collect();
    let Some(first) = unknown.first() else { return Ok(()) };
    let names = unknown.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    let noun = if unknown.len() == 1 { "argument" } else { "arguments" };
    let valid = if valid.is_empty() { "none".to_string() } else { valid.join(", ") };
    Err(bad_args(first, format!("{tool} has no {noun} {names}. Valid arguments: {valid}. Nothing was run.")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_tool_that_can_be_held_names_wait_ms() {
        for t in super::super::tools::tool_list() {
            let name = t["name"].as_str().unwrap_or_default();
            if super::super::hold::holds(name) {
                assert!(t.pointer("/inputSchema/properties/wait_ms").is_some(), "{name}");
            }
        }
    }
}
