//! The user's schema and Edit schema tabs as agents see them (phases 34 and
//! 35): their lines in `list_tabs`, and the refusal of every tool that is
//! handed one. Neither has rows, SQL or a transaction, and no tool edits a
//! draft or applies it.
//!
//! Not here: the tabs themselves (workspace/schema_ui.rs, edit_ui.rs) and
//! what they show (`jnana_schema`).

use gpui_kit::{App, Entity};
use serde_json::{Value, json};

use super::errors::{AgentError, bad_args};
use super::{ClientId, Hub, Target, handles};
use crate::workspace::Workspace;

/// One of those tabs, as a call may name it.
struct Page {
    id: u64,
    /// "orders, schema", "orders, edit schema".
    full: String,
    schema: String,
    /// Empty for a table not created yet.
    name: String,
    connection: uuid::Uuid,
    /// An Edit schema tab's line for agents.
    edit: Option<String>,
}

impl Page {
    /// "public.orders".
    fn table(&self) -> Option<String> {
        (!self.name.is_empty()).then(|| format!("{}.{}", self.schema, self.name))
    }
}

fn pages(ws: &Entity<Workspace>, cx: &App) -> Vec<Page> {
    let ws = ws.read(cx);
    let schemas = ws.schema_tabs().into_iter().map(|tab| {
        let id = tab.entity_id().as_u64();
        let t = tab.read(cx);
        Page { id, full: t.full_title().to_string(), schema: t.schema().to_string(), name: t.name().to_string(), connection: t.connection(), edit: None }
    });
    let edits = ws.edit_tabs().into_iter().map(|tab| {
        let id = tab.entity_id().as_u64();
        let t = tab.read(cx);
        Page {
            id,
            full: t.full_title().to_string(),
            schema: t.schema().to_string(),
            name: t.name().to_string(),
            connection: t.connection(),
            edit: Some(t.agent_line().to_string()),
        }
    });
    schemas.chain(edits).collect()
}

/// `list_tabs`' lines for them, each with a file handle so that a call naming
/// one is told what it is.
pub(super) fn listed(client: ClientId, ws: Option<&Entity<Workspace>>, cx: &mut App) -> Vec<Value> {
    let Some(ws) = ws else { return Vec::new() };
    pages(ws, cx)
        .into_iter()
        .map(|page| {
            let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, handles::Kind::File, page.id));
            let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
            let mut entry = json!({
                "handle": handle,
                "kind": if page.edit.is_some() { "edit_schema" } else { "schema" },
                "id": page.id,
                "title": page.full,
                "connection": registry.profile(page.connection).map(|p| p.display_name()),
            });
            if let Some(table) = page.table() {
                entry["table"] = json!(table);
            }
            if let Some(line) = &page.edit {
                entry["line"] = json!(line);
            }
            entry
        })
        .collect()
}

/// The refusal for a call whose `file` or `terminal` names one: by handle, id
/// or full title; with `by_name`, also by the table's name when no tab that
/// could be meant has it (asked only once a closed table tab has had its
/// chance to come back).
pub(super) fn refusal(client: ClientId, args: &Value, by_name: bool, t: &Target, cx: &mut App) -> Option<AgentError> {
    let ws = t.startup.read(cx).workspace()?;
    let pages = pages(&ws, cx);
    if pages.is_empty() {
        return None;
    }
    let (arg, key) = ["file", "terminal"].into_iter().find_map(|arg| match args.get(arg)? {
        Value::Number(n) => Some((arg, n.to_string())),
        Value::String(s) => Some((arg, s.trim().to_string())),
        _ => None,
    })?;
    let by_handle = Hub::global(cx).read(cx).resolve_handle(client, handles::Kind::File, &key);
    let found = match pages.iter().find(|p| by_handle == Some(p.id) || p.id.to_string() == key || p.full == key) {
        Some(page) => page,
        None if !by_name => return None,
        None => {
            // A bare name is the table tab's (or a terminal's) while one is open.
            let taken = match arg {
                "file" => ws.read(cx).all_query_tabs().iter().any(|q| {
                    let q = q.read(cx);
                    q.title().as_ref() == key
                        || q.file_path().is_some_and(|p| p.to_string_lossy() == key || p.file_name().is_some_and(|n| n.to_string_lossy() == key.as_str()))
                        || q.home_target().is_some_and(|t| t.name().as_ref() == key || format!("{}.{}", t.schema(), t.name()) == key)
                }),
                _ => ws.read(cx).terminal_tabs().iter().any(|t| t.read(cx).title().as_ref() == key),
            };
            pages.iter().find(|p| !taken && (p.name == key || p.table().is_some_and(|table| table == key)))?
        }
    };
    let table = found.table();
    let rows = table.as_ref().map(|table| format!("for its rows use the table tab (open_table {{ table: \"{table}\", connection }}); "));
    let what = table.unwrap_or_else(|| format!("a new table in {}", found.schema));
    Some(match found.edit {
        None => bad_args(arg, format!("that is the schema tab of {what}, which has no rows, SQL or transaction: nothing was done"))
            .hint(format!("{}for its columns and keys, describe or relations", rows.unwrap_or_default())),
        Some(_) => bad_args(arg, format!("that is the Edit schema tab of {what}, which only the user edits and applies: nothing was done"))
            .hint(format!(
                "{}change a schema with DDL in your terminal (run), which the user decides on; for its columns and keys, describe or relations",
                rows.unwrap_or_default()
            )),
    })
}
