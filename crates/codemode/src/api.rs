//! The `jnana.*` API as the code sees it: built from the tools' names,
//! descriptions and JSON schemas. Gives the TypeScript declarations
//! (`codemode.describe`) and a ranked search (`codemode.search`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One tool the code may call as `jnana.<name>(args)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// The tool's input JSON schema (as in MCP `tools/list`).
    pub input_schema: Value,
    /// The answer's JSON schema, when the tool has one; `any` otherwise.
    #[serde(default)]
    pub output_schema: Option<Value>,
}

impl ToolSpec {
    pub fn new(name: impl Into<String>, description: impl Into<String>, input_schema: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            output_schema: None,
        }
    }
}

/// One search hit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    /// "jnana.run", "codemode.describe".
    pub path: String,
    /// The first sentence of the description.
    pub summary: String,
}

/// The API offered to code: the host tools plus `codemode.*` and `console`.
#[derive(Clone, Debug, Default)]
pub struct Api {
    tools: Vec<ToolSpec>,
}

/// The fixed `codemode` functions: (name, signature, description).
const CODEMODE_FNS: &[(&str, &str, &str)] = &[
    (
        "search",
        "search(query: string): Promise<{ results: { path: string; summary: string }[] }>",
        "Find functions of the jnana API by words in their name or description. An empty query lists them all.",
    ),
    (
        "describe",
        "describe(path: string): Promise<string>",
        "TypeScript declarations of a function (\"jnana.run\"), or of a whole namespace (\"jnana\", \"codemode\").",
    ),
    (
        "save",
        "save(name: string, a: { code: string; description: string }): Promise<{ status: \"saved\" | \"replaced\"; name: string; replaced: boolean; bytes: number; lines: number }>",
        "Saves `code` (the source of an async arrow function, as a string; never this run's own code) under a name, for any agent to run again with codemode.run. Saving under an existing name replaces it, and the answer says so. At most 64 KB each and 200 pieces.",
    ),
    (
        "run",
        "run(name: string, input?: unknown): Promise<unknown>",
        "Runs saved code inside this run: its function gets input, and its steps show like this run's own and pass the same approvals.",
    ),
    (
        "list",
        "list(): Promise<{ name: string; description: string; saved_by: string }[]>",
        "The saved code agents can run.",
    ),
    (
        "get",
        "get(name: string): Promise<{ name: string; description: string; code: string; saved_by: string }>",
        "One piece of saved code, with its text.",
    ),
    (
        "remove",
        "remove(name: string): Promise<{ removed: boolean }>",
        "Removes saved code by name.",
    ),
];

const MAX_HITS: usize = 12;

impl Api {
    pub fn new(tools: Vec<ToolSpec>) -> Self {
        let mut tools = tools;
        tools.retain(|t| is_identifier(&t.name));
        Self { tools }
    }

    pub fn tools(&self) -> &[ToolSpec] {
        &self.tools
    }

    pub fn tool(&self, name: &str) -> Option<&ToolSpec> {
        self.tools.iter().find(|t| t.name == name)
    }

    pub fn tool_names(&self) -> Vec<String> {
        self.tools.iter().map(|t| t.name.clone()).collect()
    }

    /// Ranked search over `jnana.*` and `codemode.*`, best first.
    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|w| !w.is_empty())
            .map(|w| w.to_lowercase())
            .collect();
        let mut entries: Vec<(String, String, String)> = self
            .tools
            .iter()
            .map(|t| (format!("jnana.{}", t.name), t.name.clone(), t.description.clone()))
            .collect();
        entries.extend(
            CODEMODE_FNS
                .iter()
                .map(|(n, _, d)| (format!("codemode.{n}"), (*n).to_string(), (*d).to_string())),
        );
        let mut scored: Vec<(u32, usize, SearchHit)> = entries
            .into_iter()
            .enumerate()
            .filter_map(|(i, (path, name, desc))| {
                let score = if words.is_empty() { 1 } else { score(&words, &name, &desc) };
                (score > 0).then(|| {
                    (
                        score,
                        i,
                        SearchHit {
                            path,
                            summary: first_sentence(&desc),
                        },
                    )
                })
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let limit = if words.is_empty() { usize::MAX } else { MAX_HITS };
        scored.into_iter().take(limit).map(|(_, _, h)| h).collect()
    }

    /// TypeScript declarations for a path: "jnana", "codemode", "jnana.run"
    /// (or just "run"). `None` when nothing has that path.
    pub fn describe(&self, path: &str) -> Option<String> {
        let path = path.trim();
        match path {
            "" | "jnana" => return Some(self.dts_jnana()),
            "codemode" => return Some(dts_codemode()),
            "JnanaError" => return Some(DTS_ERROR.to_string()),
            _ => {}
        }
        if let Some(name) = path.strip_prefix("codemode.") {
            let (_, sig, desc) = CODEMODE_FNS.iter().find(|(n, _, _)| *n == name)?;
            return Some(format!(
                "declare const codemode: {{\n{}  {sig};\n}};\n",
                doc_comment(desc, "  ")
            ));
        }
        let name = path.strip_prefix("jnana.").unwrap_or(path);
        let tool = self.tool(name)?;
        Some(format!("declare const jnana: {{\n{}}};\n\n{DTS_ERROR}", tool_decl(tool)))
    }

    /// The whole API's declarations: `jnana`, `codemode`, `console`, `JnanaError`.
    pub fn dts(&self) -> String {
        format!(
            "{}\n{}\n{DTS_ERROR}\ndeclare const console: {{ log(...args: unknown[]): void }};\n",
            self.dts_jnana(),
            dts_codemode()
        )
    }

    fn dts_jnana(&self) -> String {
        let mut out = String::from("declare const jnana: {\n");
        for t in &self.tools {
            out.push_str(&tool_decl(t));
        }
        out.push_str("};\n");
        out
    }
}

const DTS_ERROR: &str = "/** Thrown when a jnana.* call answers an error, or a step is refused or declined. */\ndeclare class JnanaError extends Error {\n  code: string;\n  hint?: string;\n  data?: unknown;\n}\n";

fn dts_codemode() -> String {
    let mut out = String::from("declare const codemode: {\n");
    for (_, sig, desc) in CODEMODE_FNS {
        out.push_str(&doc_comment(desc, "  "));
        out.push_str(&format!("  {sig};\n"));
    }
    out.push_str("};\n");
    out
}

fn tool_decl(t: &ToolSpec) -> String {
    let args = ts_type(&t.input_schema, 1);
    let ret = t
        .output_schema
        .as_ref()
        .map(|s| ts_type(s, 1))
        .unwrap_or_else(|| "any".to_string());
    let optional = t
        .input_schema
        .get("required")
        .and_then(Value::as_array)
        .is_none_or(|r| r.is_empty());
    format!(
        "{}  {}(a{}: {args}): Promise<{ret}>;\n",
        doc_comment(&t.description, "  "),
        t.name,
        if optional { "?" } else { "" }
    )
}

fn doc_comment(text: &str, indent: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() == 1 {
        return format!("{indent}/** {} */\n", lines[0].replace("*/", "* /"));
    }
    let mut out = format!("{indent}/**\n");
    for l in lines {
        out.push_str(&format!("{indent} * {}\n", l.replace("*/", "* /").trim_end()));
    }
    out.push_str(&format!("{indent} */\n"));
    out
}

/// A JSON schema as a TypeScript type, indented for nesting `depth`.
pub fn ts_type(schema: &Value, depth: usize) -> String {
    let Some(obj) = schema.as_object() else {
        return if schema == &Value::Bool(false) { "never".into() } else { "any".into() };
    };
    if let Some(c) = obj.get("const") {
        return literal(c);
    }
    if let Some(e) = obj.get("enum").and_then(Value::as_array) {
        let parts: Vec<String> = e.iter().map(literal).collect();
        return if parts.is_empty() { "never".into() } else { parts.join(" | ") };
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(alts) = obj.get(key).and_then(Value::as_array) {
            let parts: Vec<String> = alts.iter().map(|a| ts_type(a, depth)).collect();
            return parts.join(" | ");
        }
    }
    match obj.get("type") {
        Some(Value::Array(types)) => {
            let parts: Vec<String> = types
                .iter()
                .map(|t| {
                    let mut o = obj.clone();
                    o.insert("type".into(), t.clone());
                    ts_type(&Value::Object(o), depth)
                })
                .collect();
            parts.join(" | ")
        }
        Some(Value::String(t)) => match t.as_str() {
            "string" => "string".into(),
            "number" | "integer" => "number".into(),
            "boolean" => "boolean".into(),
            "null" => "null".into(),
            "array" => {
                let item = obj.get("items").map(|i| ts_type(i, depth)).unwrap_or_else(|| "any".into());
                if item.contains(' ') && !item.starts_with('{') {
                    format!("({item})[]")
                } else {
                    format!("{item}[]")
                }
            }
            "object" => object_type(obj, depth),
            _ => "any".into(),
        },
        _ if obj.contains_key("properties") => object_type(obj, depth),
        _ => "any".into(),
    }
}

fn object_type(obj: &serde_json::Map<String, Value>, depth: usize) -> String {
    let Some(props) = obj.get("properties").and_then(Value::as_object) else {
        return "Record<string, any>".into();
    };
    if props.is_empty() {
        return "{}".into();
    }
    let required: Vec<&str> = obj
        .get("required")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let indent = "  ".repeat(depth + 1);
    let mut out = String::from("{\n");
    for (name, p) in props {
        if let Some(d) = p.get("description").and_then(Value::as_str) {
            out.push_str(&doc_comment(d, &indent));
        }
        let key = if is_identifier(name) { name.clone() } else { format!("{name:?}") };
        let opt = if required.contains(&name.as_str()) { "" } else { "?" };
        out.push_str(&format!("{indent}{key}{opt}: {};\n", ts_type(p, depth + 1)));
    }
    out.push_str(&"  ".repeat(depth));
    out.push('}');
    out
}

fn literal(v: &Value) -> String {
    match v {
        Value::String(s) => format!("{s:?}"),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn first_sentence(text: &str) -> String {
    let text = text.trim();
    let line = text.lines().next().unwrap_or("");
    match line.find(". ") {
        Some(i) => line[..=i].to_string(),
        None => line.to_string(),
    }
}

fn score(words: &[String], name: &str, desc: &str) -> u32 {
    let name_l = name.to_lowercase();
    let parts: Vec<&str> = name_l.split('_').collect();
    let desc_l = desc.to_lowercase();
    let mut total = 0;
    for w in words {
        let w = w.as_str();
        if name_l == w {
            total += 100;
        } else if parts.contains(&w) {
            total += 30;
        } else if name_l.contains(w) {
            total += 15;
        }
        let stem = w.trim_end_matches('s');
        if !stem.is_empty() && desc_l.contains(stem) {
            total += 3;
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn api() -> Api {
        Api::new(vec![
            ToolSpec::new(
                "run",
                "Run one SQL statement in an agent terminal. Shown to the user.",
                json!({"type":"object","properties":{
                    "terminal":{"type":"string"},
                    "sql":{"type":"string","description":"The statement."},
                    "wait_s":{"type":"integer"}},
                    "required":["terminal","sql"]}),
            ),
            ToolSpec::new(
                "search_columns",
                "Find columns by name across schemas.",
                json!({"type":"object","properties":{
                    "pattern":{"type":"string"},
                    "kind":{"enum":["table","view"]},
                    "limit":{"type":["integer","null"]}}}),
            ),
            ToolSpec::new("list_connections", "List saved connections.", json!({"type":"object"})),
        ])
    }

    #[test]
    fn describe_gives_typescript() {
        let d = api().describe("jnana.run").unwrap();
        assert!(d.contains("run(a: {"), "{d}");
        assert!(d.contains("terminal: string;"), "{d}");
        assert!(d.contains("wait_s?: number;"), "{d}");
        assert!(d.contains("/** The statement. */"), "{d}");
        assert!(d.contains("): Promise<any>;"), "{d}");
        let s = api().describe("search_columns").unwrap();
        assert!(s.contains("search_columns(a?: {"), "{s}");
        assert!(s.contains(r#"kind?: "table" | "view";"#), "{s}");
        assert!(s.contains("limit?: number | null;"), "{s}");
        assert!(api().describe("jnana.nope").is_none());
        let all = api().describe("jnana").unwrap();
        assert!(all.starts_with("declare const jnana: {"));
        assert!(all.contains("list_connections(a?: Record<string, any>)"), "{all}");
        assert!(api().describe("codemode").unwrap().contains("search(query: string)"));
        assert!(api().dts().contains("declare class JnanaError"));
    }

    #[test]
    fn search_ranks_by_name_then_description() {
        let hits = api().search("columns");
        assert_eq!(hits[0].path, "jnana.search_columns");
        assert_eq!(hits[0].summary, "Find columns by name across schemas.");
        let hits = api().search("sql statement");
        assert_eq!(hits[0].path, "jnana.run");
        assert!(api().search("zebra").is_empty());
        let all = api().search("");
        assert_eq!(all.len(), 3 + CODEMODE_FNS.len(), "three tools and the codemode functions");
        assert_eq!(api().search("describe")[0].path, "codemode.describe");
    }

    /// Saved code (decision 4): codemode.save, run, list, get and remove
    /// are described and found like the rest.
    #[test]
    fn saved_code_functions_are_described() {
        let names: Vec<&str> = CODEMODE_FNS.iter().map(|(n, _, _)| *n).collect();
        assert_eq!(names, ["search", "describe", "save", "run", "list", "get", "remove"]);
        for name in &names {
            let d = api().describe(&format!("codemode.{name}")).unwrap_or_else(|| panic!("codemode.{name}"));
            assert!(d.starts_with("declare const codemode: {"), "{d}");
            assert!(d.contains(&format!("{name}(")), "{d}");
        }
        assert!(api().describe("codemode.nope").is_none());
        assert!(api().describe("codemode").unwrap().contains("save(name: string"));
        assert!(api().search("saved").iter().any(|h| h.path.starts_with("codemode.")));
    }

    #[test]
    fn bad_names_are_dropped() {
        let a = Api::new(vec![ToolSpec::new("not-a-name", "", json!({}))]);
        assert!(a.tools().is_empty());
    }
}
