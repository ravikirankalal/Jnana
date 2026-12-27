//! The user's schema tabs as agents see them (phase 34): their lines in
//! `list_tabs`, and the refusal of every tool that is handed one. A schema
//! tab has no rows, SQL or transaction; what it shows, agents have from
//! `describe` and `relations`.
//!
//! Not here: the tabs themselves (workspace/schema_ui.rs) and what they show
//! (`jnana_schema`).

use gpui_kit::{App, Entity};
use jnana_schema::SchemaTab;
use serde_json::{Value, json};

use super::errors::{AgentError, bad_args};
use super::{ClientId, Hub, Target, handles};
use crate::workspace::Workspace;

/// `list_tabs`' lines for the schema tabs, each with a file handle so that a
/// call naming one is told what it is.
pub(super) fn listed(client: ClientId, ws: Option<&Entity<Workspace>>, cx: &mut App) -> Vec<Value> {
    let tabs: Vec<Entity<SchemaTab>> = ws.map(|w| w.read(cx).schema_tabs()).unwrap_or_default();
    tabs.iter()
        .map(|tab| {
            let id = tab.entity_id().as_u64();
            let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, handles::Kind::File, id));
            let t = tab.read(cx);
            let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
            json!({
                "handle": handle,
                "kind": "schema",
                "id": id,
                "title": t.full_title().to_string(),
                "table": format!("{}.{}", t.schema(), t.name()),
                "connection": registry.profile(t.connection()).map(|p| p.display_name()),
            })
        })
        .collect()
}

/// The refusal for a call whose `file` or `terminal` names a schema tab: by
/// handle, id or "orders, schema"; with `by_name`, also by the table's name
/// when no tab that could be meant has it (asked only once a closed table
/// tab has had its chance to come back).
pub(super) fn refusal(client: ClientId, args: &Value, by_name: bool, t: &Target, cx: &mut App) -> Option<AgentError> {
    let ws = t.startup.read(cx).workspace()?;
    let tabs = ws.read(cx).schema_tabs();
    if tabs.is_empty() {
        return None;
    }
    let (arg, key) = ["file", "terminal"].into_iter().find_map(|arg| match args.get(arg)? {
        Value::Number(n) => Some((arg, n.to_string())),
        Value::String(s) => Some((arg, s.trim().to_string())),
        _ => None,
    })?;
    let by_handle = Hub::global(cx).read(cx).resolve_handle(client, handles::Kind::File, &key);
    let named = |tab: &Entity<SchemaTab>, cx: &App| {
        let t = tab.read(cx);
        t.name().as_ref() == key || format!("{}.{}", t.schema(), t.name()) == key
    };
    let exact = tabs.iter().find(|tab| {
        let id = tab.entity_id().as_u64();
        by_handle == Some(id) || id.to_string() == key || tab.read(cx).full_title().as_ref() == key
    });
    let found = match exact {
        Some(tab) => tab,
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
            tabs.iter().find(|tab| !taken && named(tab, cx))?
        }
    };
    let found = found.read(cx);
    let table = format!("{}.{}", found.schema(), found.name());
    Some(
        bad_args(arg, format!("that is the schema tab of {table}, which has no rows, SQL or transaction: nothing was done")).hint(format!(
            "for its rows use the table tab (open_table {{ table: \"{table}\", connection }}); for its columns and keys, describe or relations"
        )),
    )
}
