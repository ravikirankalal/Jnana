//! Phase 14f: knowing the schema in one call (E7). `search_columns` and
//! `relations` read the connection's catalog (no SQL in the terminal, as
//! `describe`), and the catalog is also offered as read-only MCP resources:
//! `jnana://<connection>/schema` and `jnana://<connection>/table/<schema.name>`.
//!
//! Both read `jnana_db`'s batched catalog queries (`all_columns`,
//! `foreign_keys`) through the metadata lane, like `list_objects`.

use gpui_kit::AsyncApp;
use jnana_connections::{ConnStatus, ConnectionRegistry, MetaSource};
use jnana_db::{ForeignKey, MetaRequest};
use serde_json::{Value, json};

use super::collab_tools::begin_step;
use super::errors::{AgentError, Code, bad_args, err};
use super::object_tools::{catalog_error, catalog_target, describe_one, find, not_connected, source_of};
use super::tools::{Res, resolve_connection, str_arg};
use super::{ClientId, Target};
use crate::agent_steps::AgentState;
use jnana_terminal::RunBy;

pub const TOOLS: [&str; 2] = ["search_columns", "relations"];
/// The bridge's `resources/list` and `resources/read`, as calls to Jnana.
pub const RESOURCE_CALLS: [&str; 2] = ["resources_list", "resource_read"];

/// Columns `search_columns` returns at most.
const MAX_COLUMNS: usize = 100;
const MAX_DEPTH: u64 = 3;

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    Some(match tool {
        "search_columns" => search_columns(client, args, t, cx).await,
        "relations" => relations(client, args, t, cx).await,
        "resources_list" => Ok(resources_list(cx)),
        "resource_read" => resource_read(args, cx).await,
        _ => return None,
    })
}

/// One foreign key, as `relations` gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: String,
    pub from_columns: Vec<String>,
    pub to: String,
    pub to_columns: Vec<String>,
    pub on_delete: Option<String>,
}

impl Edge {
    fn json(&self) -> Value {
        json!({ "from": self.from, "columns": self.from_columns, "to": self.to, "to_columns": self.to_columns, "on_delete": self.on_delete })
    }
}

impl From<&ForeignKey> for Edge {
    fn from(k: &ForeignKey) -> Self {
        Edge {
            from: format!("{}.{}", k.from.0, k.from.1),
            from_columns: k.from_cols.clone(),
            to: format!("{}.{}", k.to.0, k.to.1),
            to_columns: k.to_cols.clone(),
            on_delete: k.on_delete.clone(),
        }
    }
}

/// The edges within `depth` steps of `object` (`schema.name`), both ways.
pub fn around(edges: &[Edge], object: &str, depth: u64) -> (Vec<Edge>, Vec<Edge>) {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut seen = vec![object.to_string()];
    let mut frontier = vec![object.to_string()];
    let (mut references, mut referenced_by) = (Vec::new(), Vec::new());
    for _ in 0..depth.clamp(1, MAX_DEPTH) {
        let mut next = Vec::new();
        for at in &frontier {
            for e in edges {
                if same(&e.from, at) && !references.contains(e) {
                    references.push(e.clone());
                    if !seen.iter().any(|s| same(s, &e.to)) {
                        seen.push(e.to.clone());
                        next.push(e.to.clone());
                    }
                }
                if same(&e.to, at) && !referenced_by.contains(e) {
                    referenced_by.push(e.clone());
                    if !seen.iter().any(|s| same(s, &e.from)) {
                        seen.push(e.from.clone());
                        next.push(e.from.clone());
                    }
                }
            }
        }
        frontier = next;
    }
    (references, referenced_by)
}

/// Columns whose name has every word of `query` (and, with `types`, whose
/// type has one of them).
pub fn column_matches(name: &str, data_type: &str, words: &[String], types: &[String]) -> bool {
    let name = name.to_lowercase();
    let data_type = data_type.to_lowercase();
    words.iter().all(|w| name.contains(w.as_str())) && (types.is_empty() || types.iter().any(|t| data_type.contains(t.as_str())))
}

async fn search_columns(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_string();
    // "customer id" also finds customer_id.
    let words: Vec<String> = query.split(|c: char| c.is_whitespace() || c == '_').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let types: Vec<String> = args.get("types").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect()).unwrap_or_default();
    if words.is_empty() && types.is_empty() {
        return Err(bad_args("query", "\"query\" (words of a column name) or \"types\" is required"));
    }
    let (connection, tab) = cx.update(|cx| catalog_target(client, args, cx))?;
    let source = source_of(connection, cx)?;
    // One schema: the one named, else the terminal's current one (every
    // schema can be huge on Oracle; the connection's with no terminal); "*"
    // searches them all.
    let schema = match str_arg(args, "schema") {
        Some("*") => None,
        Some(s) => Some(s.to_string()),
        None => cx.update(|cx| {
            let registry = ConnectionRegistry::global(cx).read(cx);
            let key = tab.as_ref().and_then(|tab| tab.read(cx).session_key()).or_else(|| registry.primary(connection))?;
            registry.current_schema(key).map(|s| s.to_string())
        }),
    };
    let columns = source.all_columns(schema.as_deref(), MetaRequest::now(None)).await.map_err(catalog_error)?;
    let hits: Vec<Value> = columns
        .iter()
        .filter(|(_, _, c)| column_matches(&c.name, &c.data_type, &words, &types))
        .map(|(s, t, c)| json!({ "table": format!("{s}.{t}"), "column": c.name, "type": c.data_type, "nullable": c.nullable, "primary_key": c.primary_key }))
        .collect();
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let title = if query.is_empty() { format!("Searched columns of type {}", types.join(", ")) } else { format!("Searched columns for “{query}”") };
    let mut out = json!({
        "found": hits.len(),
        "schema": schema.unwrap_or_else(|| "*".into()),
        "columns": hits.iter().take(MAX_COLUMNS).cloned().collect::<Vec<_>>(),
        // More matched than the answer holds.
        "partial": hits.len() > MAX_COLUMNS,
    });
    if let Some(tab) = &tab {
        super::tools::show_tab(tab, t, cx)?;
        let (step, ix) = begin_step(tab, RunBy::Agent, &title, &reason, AgentState::Idle, cx);
        super::object_tools::outcome(tab, ix, format!("{} found", hits.len()), cx);
        out["step"] = json!(step);
    }
    Ok(out)
}

async fn relations(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let name = str_arg(args, "object").ok_or_else(|| bad_args("object", "\"object\" is required: a table, as name or schema.name"))?.to_string();
    let depth = args.get("depth").and_then(Value::as_u64).unwrap_or(1);
    let (connection, tab) = cx.update(|cx| catalog_target(client, args, cx))?;
    let source = source_of(connection, cx)?;
    let all = source.list_objects(MetaRequest::now(None)).await.map_err(catalog_error)?;
    let object = find(&all, &name).cloned().ok_or_else(|| bad_args("object", format!("no table or view {name}; search_objects finds names")))?;
    // Every schema: what references it may live in another one.
    let keys = source.foreign_keys(None, MetaRequest::now(None)).await.map_err(catalog_error)?;
    let edges: Vec<Edge> = keys.iter().map(Edge::from).collect();
    let full = format!("{}.{}", object.schema, object.name);
    let (references, referenced_by) = around(&edges, &full, depth);
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let mut out = json!({
        "object": full,
        "depth": depth.clamp(1, MAX_DEPTH),
        "references": references.iter().map(Edge::json).collect::<Vec<_>>(),
        "referenced_by": referenced_by.iter().map(Edge::json).collect::<Vec<_>>(),
    });
    if let Some(tab) = &tab {
        super::tools::show_tab(tab, t, cx)?;
        let (step, ix) = begin_step(tab, RunBy::Agent, &format!("Looked up the relations of {full}"), &reason, AgentState::Idle, cx);
        super::object_tools::outcome(tab, ix, format!("{} references, {} referenced by", references.len(), referenced_by.len()), cx);
        out["step"] = json!(step);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// MCP resources (read only, by the agent's access)
// ---------------------------------------------------------------------------

/// `jnana://<connection>/schema` or `jnana://<connection>/table/<schema.name>`.
#[derive(Debug, PartialEq)]
pub enum Resource {
    Schema { connection: String },
    Table { connection: String, object: String },
}

pub fn parse_uri(uri: &str) -> Option<Resource> {
    let rest = uri.trim().strip_prefix("jnana://")?;
    let (connection, path) = rest.split_once('/')?;
    let connection = percent_decode(connection);
    if connection.is_empty() {
        return None;
    }
    match path.split_once('/') {
        None if path == "schema" => Some(Resource::Schema { connection }),
        Some(("table", object)) if !object.is_empty() => Some(Resource::Table { connection, object: percent_decode(object) }),
        _ => None,
    }
}

/// `%20` and the like in a URI part, read back.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A connection name as a URI part (spaces and `/` escaped).
pub fn uri_part(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ' ' => "%20".to_string(),
            '/' => "%2F".to_string(),
            '%' => "%25".to_string(),
            '#' => "%23".to_string(),
            '?' => "%3F".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// Every connected connection the agent may see offers its schema; tables
/// are read through `resources/read` (listing every table of every
/// connection would be too long).
fn resources_list(cx: &mut AsyncApp) -> Value {
    cx.update(|cx| {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let list: Vec<Value> = registry
            .profiles()
            .iter()
            .filter(|p| matches!(registry.status(p.id), ConnStatus::Connected))
            .map(|p| {
                let name = super::tools::agent_name(p);
                json!({
                    "uri": format!("jnana://{}/schema", uri_part(&name)),
                    "name": format!("{name} schema"),
                    "description": format!("Tables and views of {name}; read jnana://{}/table/<schema.name> for one table (as describe).", uri_part(&name)),
                    "mimeType": "application/json",
                })
            })
            .collect();
        json!({ "resources": list })
    })
}

async fn resource_read(args: &Value, cx: &mut AsyncApp) -> Res {
    let uri = str_arg(args, "uri").ok_or_else(|| bad_args("uri", "\"uri\" is required"))?.to_string();
    let resource = parse_uri(&uri).ok_or_else(|| bad_args("uri", format!("{uri} isn't a Jnana resource: jnana://<connection>/schema or jnana://<connection>/table/<schema.name>")))?;
    let connection = match &resource {
        Resource::Schema { connection } | Resource::Table { connection, .. } => connection.clone(),
    };
    let (profile, _) = cx.update(|cx| resolve_connection(&connection, cx))?;
    let source = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).metadata(profile.id)).ok_or_else(|| {
        err(Code::Disconnected, format!("{connection} isn't connected")).hint("open_terminal on it connects it")
    })?;
    let all = source.list_objects(MetaRequest::now(None)).await.map_err(catalog_error)?;
    let body = match resource {
        Resource::Schema { .. } => json!({
            "connection": connection,
            "objects": all.iter().map(|o| json!({ "schema": o.schema, "name": o.name, "kind": o.kind.label(), "row_estimate": o.row_estimate })).collect::<Vec<_>>(),
        }),
        Resource::Table { object, .. } => describe_one(&source, &all, &object).await?,
    };
    Ok(json!({ "contents": [{ "uri": uri, "mimeType": "application/json", "text": serde_json::to_string_pretty(&body).unwrap_or_default() }] }))
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({ "type": ["integer", "string"], "description": "One of your terminals (its handle like t1, id or title); its connection is the one looked at. Default: the latest you opened." });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    vec![
        json!({
            "name": "search_columns",
            "description": "Columns whose name has every word of query (\"customer id\" finds customer_id), optionally only of some types (types: [\"jsonb\"]), with their table and type, in one schema: schema, else your terminal's current one (\"*\" for every schema, which can be slow on large Oracle databases). At most 100, with partial: true when more matched. From the catalog; no SQL in your terminal.",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string" },
                "types": { "type": "array", "items": { "type": "string" }, "description": "Type names (or parts of them) to keep." },
                "schema": { "type": "string", "description": "The schema to search (default: the terminal's current schema; \"*\" for all)." },
                "connection": { "type": "string", "description": "Name or id; default: your terminal's, else the only connection you work on or that is connected. No terminal is needed." },
                "terminal": terminal, "reason": reason,
            } },
        }),
        json!({
            "name": "relations",
            "description": "The foreign keys around a table: references (what it points to) and referenced_by (what points to it), as {from, columns, to, to_columns, on_delete} edges; depth (default 1, at most 3) follows them further. Across every schema. From the catalog; no SQL in your terminal.",
            "inputSchema": { "type": "object", "properties": {
                "object": { "type": "string", "description": "name or schema.name" },
                "depth": { "type": "integer" },
                "connection": { "type": "string", "description": "Name or id; default: your terminal's, else the only connection you work on or that is connected. No terminal is needed." },
                "terminal": terminal, "reason": reason,
            }, "required": ["object"] },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: &str, to: &str) -> Edge {
        Edge { from: from.into(), from_columns: vec!["x".into()], to: to.into(), to_columns: vec!["id".into()], on_delete: None }
    }

    #[test]
    fn a_foreign_key_reads_as_an_edge() {
        let k = ForeignKey {
            name: "orders_customer_fk".into(),
            from: ("shop".into(), "orders".into()),
            from_cols: vec!["customer_id".into()],
            to: ("crm".into(), "customers".into()),
            to_cols: vec!["id".into()],
            on_delete: Some("CASCADE".into()),
        };
        let e = Edge::from(&k);
        assert_eq!((e.from.as_str(), e.to.as_str()), ("shop.orders", "crm.customers"));
        assert_eq!(e.json()["columns"], json!(["customer_id"]));
        assert_eq!(e.json()["on_delete"], "CASCADE");
    }

    #[test]
    fn relations_go_both_ways_and_deeper_on_request() {
        let edges = vec![edge("shop.orders", "shop.customers"), edge("shop.order_items", "shop.orders"), edge("shop.customers", "shop.regions")];
        let (refs, by) = around(&edges, "shop.orders", 1);
        assert_eq!(refs, vec![edges[0].clone()]);
        assert_eq!(by, vec![edges[1].clone()]);
        let (refs, _) = around(&edges, "shop.orders", 2);
        assert!(refs.contains(&edges[2]), "customers → regions at depth 2");
        let (refs, _) = around(&edges, "SHOP.ORDERS", 1);
        assert_eq!(refs.len(), 1, "names compare without case");
    }

    #[test]
    fn columns_match_every_word_and_a_type() {
        let words = vec!["customer".to_string(), "id".to_string()];
        assert!(column_matches("customer_id", "integer", &words, &[]));
        assert!(!column_matches("customer_name", "text", &words, &[]));
        assert!(column_matches("payload", "jsonb", &[], &["jsonb".into()]));
        assert!(!column_matches("payload", "text", &[], &["jsonb".into()]));
    }

    #[test]
    fn resource_uris_round_trip() {
        assert_eq!(parse_uri("jnana://Local%20Postgres/schema"), Some(Resource::Schema { connection: "Local Postgres".into() }));
        assert_eq!(parse_uri("jnana://shop/table/shop.orders"), Some(Resource::Table { connection: "shop".into(), object: "shop.orders".into() }));
        assert_eq!(parse_uri(&format!("jnana://{}/schema", uri_part("jnana@localhost/shop"))), Some(Resource::Schema { connection: "jnana@localhost/shop".into() }));
        for bad in ["http://x/schema", "jnana://x", "jnana://x/tables", "jnana:///schema", "jnana://x/table/"] {
            assert_eq!(parse_uri(bad), None, "{bad}");
        }
    }
}
