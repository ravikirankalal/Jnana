//! The argument lists of the most used functions and the shape of a block,
//! for `codemode`'s description, made from the tools' schemas and the
//! declared answers so they can't drift.
//!
//! Not here: the full types (`codemode.describe`, `jnana_codemode`), the
//! schemas themselves (each tool's module, `super::super::answers`).

use serde_json::Value;

/// The functions whose arguments the description gives.
const SHOWN: [&str; 7] = ["run", "describe", "search_objects", "relations", "open_terminal", "table_query", "run_file"];
/// Arguments a script has no use for.
const LEFT_OUT: [&str; 2] = ["preview_ms", "from_history"];
/// What a script reads of a block.
const BLOCK: [&str; 7] = ["status", "error", "columns", "types", "rows", "row_count", "rows_changed"];

/// `run({reason, sql, connection?, …})`: the required arguments first.
fn signature(tool: &Value) -> Option<String> {
    let name = tool.get("name")?.as_str()?;
    let schema = tool.get("inputSchema")?;
    let required: Vec<&str> = schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let properties = schema.get("properties").and_then(Value::as_object)?;
    let optional = properties.keys().map(String::as_str).filter(|k| !required.contains(k) && !LEFT_OUT.contains(k)).map(|k| format!("{k}?"));
    let mut args: Vec<String> = required.iter().map(|k| k.to_string()).chain(optional).collect();
    // Neither is required, but one of the two must be given.
    if name == "describe" && args.iter().any(|a| a == "object?") && args.iter().any(|a| a == "objects?") {
        args.retain(|a| a != "object?" && a != "objects?");
        args.insert(0, "object | objects".to_string());
    }
    Some(format!("{name}({{{}}})", args.join(", ")))
}

/// The fields of a block of `run`'s answer, as the declared answer has them.
fn block() -> String {
    let answer = super::super::answers::schema("run").unwrap_or_default();
    let block = &answer["properties"]["blocks"]["items"];
    let required: Vec<&str> = block["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let fields: Vec<String> = BLOCK
        .iter()
        .filter(|f| block["properties"].get(**f).is_some())
        .map(|f| if required.contains(f) { f.to_string() } else { format!("{f}?") })
        .collect();
    format!("{{{}}}", fields.join(", "))
}

/// The sentences `codemode`'s description ends with.
pub(super) fn text() -> String {
    let tools = super::super::tools::tool_list();
    let signatures: Vec<String> = SHOWN.iter().filter_map(|n| tools.iter().find(|t| t["name"] == *n).and_then(signature)).collect();
    format!("No need to describe first: jnana.{}. A block of run's blocks[]: {}.", signatures.join(", jnana."), block())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_shown_and_every_block_field_is_there() {
        let text = text();
        for name in SHOWN {
            assert!(text.contains(&format!("jnana.{name}({{")), "{name}: {text}");
        }
        assert!(text.contains("jnana.run({sql, reason, ") || text.contains("jnana.run({reason, sql, "), "{text}");
        assert!(text.contains("jnana.describe({object | objects, "), "one of them is needed: {text}");
        for field in BLOCK {
            assert!(block().contains(field), "{field} left the declared block");
        }
    }
}
