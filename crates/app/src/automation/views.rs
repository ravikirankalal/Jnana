//! Tools for the views around the tabs: the explorer tree and the
//! inspector, the ⌘K palette, Preferences, Activity and Result history.

use std::time::Duration;

use gpui_kit::{App, AsyncApp, Entity};
use jnana_connections::{CatalogState, ConnectionRegistry, SchemaCatalog, StatementLog};
use jnana_db::{Lane, Origin, Preferences};
use jnana_history::HistoryTab;
use jnana_history::timeline::Item as TimelineItem;
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use super::Target;
use super::tools::{Res, in_window, parse_keys, required, resolve_connection, sleep, str_arg, workspace};
use super::ui;
use crate::Workspace;
use crate::palette::Scope;

/// Objects `explorer_read` lists per schema unless asked for more.
const OBJECTS_SHOWN: usize = 200;

// ---------------------------------------------------------------------------
// Explorer and inspector
// ---------------------------------------------------------------------------

fn connection_arg(args: &Value, ws: &Entity<Workspace>, cx: &App) -> Result<uuid::Uuid, String> {
    match str_arg(args, "connection") {
        Some(arg) => resolve_connection(arg, cx),
        None => ws.read(cx).front_connection().ok_or_else(|| "no connection in front; pass \"connection\"".to_string()),
    }
}

pub(super) async fn explorer_read(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let connection = cx.update(|cx| connection_arg(args, &ws, cx))?;
    let limit = args.get("limit").and_then(Value::as_u64).map_or(OBJECTS_SHOWN, |n| n as usize);
    let only_schema = str_arg(args, "schema").map(str::to_string);
    let mut out = cx.update(|cx| {
        let w = ws.read(cx);
        let explorer = w.explorer().read(cx);
        let catalog = SchemaCatalog::global(cx).read(cx);
        let entry = catalog.get(connection);
        let state = match entry.map(|e| &e.state) {
            None | Some(CatalogState::Empty) => json!("empty"),
            Some(CatalogState::Loading) => json!("loading"),
            Some(CatalogState::Ready) => json!("ready"),
            Some(CatalogState::Stale) => json!("stale"),
            Some(CatalogState::Failed(e)) => json!({ "failed": e }),
        };
        // Per schema: how many objects, and the first `limit` of them.
        let mut schemas: Vec<(String, usize, Vec<Value>)> = Vec::new();
        if let Some(snapshot) = catalog.snapshot(connection) {
            for o in &snapshot.objects {
                if only_schema.as_ref().is_some_and(|s| !s.eq_ignore_ascii_case(&o.schema)) {
                    continue;
                }
                let at = match schemas.iter().position(|(s, _, _)| *s == o.schema) {
                    Some(at) => at,
                    None => {
                        schemas.push((o.schema.clone(), 0, Vec::new()));
                        schemas.len() - 1
                    }
                };
                let (_, count, objects) = &mut schemas[at];
                *count += 1;
                if objects.len() < limit {
                    objects.push(json!({ "name": o.name, "kind": format!("{:?}", o.kind), "rows": o.row_estimate, "bytes": o.size_bytes }));
                }
            }
        }
        json!({
            "connection": connection.to_string(),
            "active": ConnectionRegistry::global(cx).read(cx).active().map(|a| a.to_string()),
            "sidebar_visible": w.is_sidebar_visible(),
            "catalog": state,
            "refreshing": explorer.is_refreshing(cx),
            "selected": explorer.selected_object(cx).map(|(_, s, n)| format!("{s}.{n}")),
            "revealed": explorer.revealed_table().map(|(_, s, n)| format!("{s}.{n}")),
            "schemas": schemas.into_iter().map(|(s, count, objects)| json!({ "schema": s, "count": count, "objects": objects })).collect::<Vec<_>>(),
        })
    });
    // What the tree draws (its visible rows) and the filter box, from the
    // window's accessibility tree.
    match ui::tree(t, cx).await {
        Ok(nodes) => {
            let tree: Vec<Value> = nodes
                .iter()
                .filter(|n| n.role == "TreeItem" && n.view.as_deref().is_some_and(|v| v.contains("Explorer") || v.contains("Tree")))
                .map(|n| json!({ "label": n.label, "expanded": n.expanded, "selected": n.selected }))
                .collect();
            let filter = nodes
                .iter()
                .find(|n| n.placeholder.as_deref().is_some_and(|p| p.starts_with("Filter, or ?")))
                .map(|n| n.value.clone().unwrap_or_default());
            out["tree"] = json!(tree);
            out["filter"] = json!(filter);
        }
        Err(e) => out["tree_error"] = json!(e),
    }
    Ok(out)
}

pub(super) async fn explorer_open(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let connection = cx.update(|cx| connection_arg(args, &ws, cx))?;
    // "schema.table", or schema and table apart.
    let (schema, table) = match (str_arg(args, "schema"), str_arg(args, "table")) {
        (Some(s), Some(t)) => (s.to_string(), t.to_string()),
        (None, Some(path)) => match path.split_once('.') {
            Some((s, t)) => (s.to_string(), t.to_string()),
            None => {
                let path = path.to_string();
                let schema = cx
                    .update(|cx| {
                        SchemaCatalog::global(cx)
                            .read(cx)
                            .snapshot(connection)
                            .and_then(|s| s.objects.iter().find(|o| o.name.eq_ignore_ascii_case(&path)).map(|o| o.schema.clone()))
                    })
                    .ok_or(format!("no table {path} in the catalog; pass \"schema\""))?;
                (schema, path)
            }
        },
        _ => return Err("pass \"table\" (\"schema.table\" or a name) and optionally \"schema\"".into()),
    };
    let before: Vec<u64> = cx.update(|cx| ws.read(cx).all_query_tabs().iter().map(|q| q.entity_id().as_u64()).collect());
    in_window(t, cx, |window, cx| ws.update(cx, |w, cx| w.open_table_tab(connection, schema.clone().into(), table.clone().into(), window, cx)))?;
    sleep(cx, Duration::from_millis(100)).await;
    Ok(cx.update(|cx| {
        let w = ws.read(cx);
        let front = w.front_query();
        json!({
            "query": front.as_ref().map(|q| q.entity_id().as_u64()),
            "title": front.as_ref().map(|q| q.read(cx).title().to_string()),
            "new_tab": front.as_ref().is_some_and(|q| !before.contains(&q.entity_id().as_u64())),
            "table": format!("{schema}.{table}"),
        })
    }))
}

pub(super) fn inspector_read(t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    Ok(cx.update(|cx| {
        let w = ws.read(cx);
        let inspector = w.inspector().read(cx);
        let (tab, details, blocked) = inspector.shown();
        let details = details.map(|(d, parts)| {
            json!({
                "parts_read": parts.iter().map(|p| format!("{p:?}")).collect::<Vec<_>>(),
                "kind": format!("{:?}", d.kind),
                "row_estimate": d.row_estimate,
                "size_bytes": d.size_bytes,
                "columns": d.columns.iter().map(|c| json!({
                    "name": c.name, "type": c.data_type, "nullable": c.nullable, "pk": c.primary_key, "fk": c.foreign_key, "default": c.default,
                })).collect::<Vec<_>>(),
                "indexes": d.indexes.iter().map(|i| json!({ "name": i.name, "primary": i.primary, "unique": i.unique, "method": i.method })).collect::<Vec<_>>(),
                "constraints": d.constraints.iter().map(|c| json!({ "name": c.name, "kind": format!("{:?}", c.kind), "columns": c.columns, "definition": c.definition })).collect::<Vec<_>>(),
                "ddl": match &d.ddl { Ok(s) => json!(s), Err(e) => json!({ "error": e }) },
            })
        });
        json!({
            "visible": w.is_inspector_visible(),
            "object": inspector.object().map(|(c, s, n)| json!({ "connection": c.to_string(), "schema": s, "name": n })),
            "from_tab": inspector.from_tab(),
            "tab": tab,
            "blocked": blocked,
            "details": details,
        })
    }))
}

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

fn scope_named(name: &str) -> Result<Scope, String> {
    Scope::TABS
        .into_iter()
        .chain([Scope::Help])
        .find(|s| s.label().eq_ignore_ascii_case(name) || s.prefix().is_some_and(|p| name == p.to_string()))
        .or(match name.to_ascii_lowercase().as_str() {
            "queries" | "recent" | "recent queries" => Some(Scope::Queries),
            "help" => Some(Scope::Help),
            _ => None,
        })
        .ok_or_else(|| format!("scope {name}: use one of {}", Scope::TABS.iter().map(|s| s.label()).collect::<Vec<_>>().join(", ")))
}

fn palette_now(cx: &mut AsyncApp) -> Value {
    cx.update(|cx| crate::palette::open_snapshot(cx)).map_or_else(|| json!({ "open": false }), |mut v| {
        v["open"] = json!(true);
        v
    })
}

async fn press_keys(keys: &str, t: &Target, cx: &mut AsyncApp) -> Result<(), String> {
    let keys = parse_keys(keys)?;
    in_window(t, cx, |window, cx| {
        for k in keys {
            window.dispatch_keystroke(k, cx);
        }
    })?;
    sleep(cx, Duration::from_millis(30)).await;
    Ok(())
}

pub(super) async fn palette_open(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let scope = str_arg(args, "scope").map(scope_named).transpose()?;
    if cx.update(|cx| crate::palette::open_snapshot(cx)).is_none() {
        in_window(t, cx, |window, cx| {
            ws.update(cx, |w, cx| match scope {
                Some(Scope::Queries) => w.open_recent_queries(window, cx),
                _ => w.open_palette(window, cx),
            })
        })?;
        // It opens on the next turn, focused.
        let started = std::time::Instant::now();
        while cx.update(|cx| crate::palette::open_snapshot(cx)).is_none() {
            if started.elapsed() > Duration::from_secs(3) {
                return Err("the palette didn't open".into());
            }
            sleep(cx, Duration::from_millis(30)).await;
        }
    }
    // Another scope: its prefix in the box, as typed.
    let mut text = String::new();
    if let Some(scope) = scope
        && !matches!(scope, Scope::All | Scope::Queries)
        && let Some(p) = scope.prefix()
    {
        text.push(p);
    }
    if let Some(q) = args.get("query").and_then(Value::as_str) {
        text.push_str(q);
    }
    if !text.is_empty() {
        ui::type_text(&json!({ "text": text }), t, cx)?;
    }
    // Typed searches read History and the catalog in the background.
    sleep(cx, Duration::from_millis(args.get("settle_ms").and_then(Value::as_u64).unwrap_or(150))).await;
    Ok(palette_now(cx))
}

pub(super) fn palette_read(cx: &mut AsyncApp) -> Res {
    Ok(palette_now(cx))
}

pub(super) async fn palette_pick(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let snap = cx.update(|cx| crate::palette::open_snapshot(cx)).ok_or("no palette is open; palette_open first")?;
    let rows = snap["rows"].as_array().cloned().unwrap_or_default();
    let selectable: Vec<&Value> = rows.iter().filter(|r| r.get("index").is_some_and(|i| !i.is_null())).collect();
    let target = match (args.get("index").and_then(Value::as_u64), str_arg(args, "label")) {
        (Some(i), _) => i as usize,
        (None, Some(label)) => {
            let find = |exact: bool| {
                selectable.iter().find_map(|r| {
                    let l = r["label"].as_str().unwrap_or_default();
                    let hit = if exact { l.eq_ignore_ascii_case(label) } else { l.to_lowercase().contains(&label.to_lowercase()) };
                    hit.then(|| r["index"].as_u64().unwrap_or(0) as usize)
                })
            };
            find(true).or_else(|| find(false)).ok_or(format!("no row \"{label}\" in the palette"))?
        }
        (None, None) => snap["selected"].as_u64().unwrap_or(0) as usize,
    };
    if target >= selectable.len() {
        return Err(format!("the palette has {} rows to pick", selectable.len()));
    }
    let picked = selectable[target].clone();
    let selected = snap["selected"].as_u64().unwrap_or(0) as usize;
    if target != selected {
        let key = if target > selected { "down" } else { "up" };
        press_keys(&vec![key; target.abs_diff(selected)].join(" "), t, cx).await?;
    }
    match str_arg(args, "action") {
        None | Some("primary") => press_keys("enter", t, cx).await?,
        Some("secondary") => press_keys("secondary-enter", t, cx).await?,
        Some(label) => {
            press_keys("secondary-k", t, cx).await?;
            let panel = palette_now(cx)["actions_panel"].as_array().cloned().ok_or("the row has no actions panel")?;
            let ix = panel
                .iter()
                .position(|e| e["label"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(label) || l.to_lowercase().contains(&label.to_lowercase())))
                .ok_or_else(|| {
                    format!("no action \"{label}\"; the row's actions are {}", panel.iter().filter_map(|e| e["label"].as_str()).collect::<Vec<_>>().join(", "))
                })?;
            if ix > 0 {
                press_keys(&vec!["down"; ix].join(" "), t, cx).await?;
            }
            press_keys("enter", t, cx).await?;
        }
    }
    sleep(cx, Duration::from_millis(150)).await;
    let ws = workspace(t, cx)?;
    let front = cx.update(|cx| {
        let w = ws.read(cx);
        w.front_query()
            .map(|q| json!({ "kind": "query", "id": q.entity_id().as_u64(), "title": q.read(cx).title().to_string() }))
            .or_else(|| w.front_terminal().map(|q| json!({ "kind": "terminal", "id": q.entity_id().as_u64(), "title": q.read(cx).title().to_string() })))
    });
    Ok(json!({ "picked": picked, "palette": palette_now(cx), "front_tab": front }))
}

// ---------------------------------------------------------------------------
// Preferences
// ---------------------------------------------------------------------------

pub(super) fn preferences_read(cx: &mut AsyncApp) -> Res {
    cx.update(|cx| {
        let prefs = AppPrefs::global(cx);
        let mut v = serde_json::to_value(prefs.prefs()).map_err(|e| e.to_string())?;
        v["load_error"] = json!(prefs.load_error());
        Ok(v)
    })
}

/// `prefs` with the value at the dotted `path` replaced, checked against
/// the preferences' own types.
fn set_path(prefs: &Preferences, path: &str, value: Value) -> Result<Preferences, String> {
    let mut v = serde_json::to_value(prefs).map_err(|e| e.to_string())?;
    let mut at = &mut v;
    let parts: Vec<&str> = path.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Err("\"key\" is empty".into());
    }
    for (i, part) in parts.iter().enumerate() {
        let obj = at.as_object_mut().ok_or_else(|| format!("{} is not a section", parts[..i].join(".")))?;
        if !obj.contains_key(*part) {
            let keys: Vec<&String> = obj.keys().collect();
            return Err(format!("no preference {}; here: {}", parts[..=i].join("."), keys.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")));
        }
        at = obj.get_mut(*part).expect("checked");
    }
    *at = value;
    value_checked(v)
}

fn value_checked(v: Value) -> Result<Preferences, String> {
    serde_json::from_value(v).map_err(|e| format!("not a valid value: {e}"))
}

pub(super) fn preferences_set(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let key = required(args, "key")?;
    let path = match str_arg(args, "section") {
        Some(section) => format!("{section}.{key}"),
        None => key.to_string(),
    };
    let value = args.get("value").cloned().ok_or("\"value\" is required")?;
    let (old, new) = cx.update(|cx| {
        let old = AppPrefs::global(cx).prefs().clone();
        set_path(&old, &path, value).map(|new| (old, new))
    })?;
    // As Preferences applies each change: the theme now, History's limits
    // in the store.
    in_window(t, cx, |window, cx| {
        let next = new.clone();
        AppPrefs::update(cx, move |p| *p = next);
        if new.theme != old.theme {
            jnana_ui::apply_theme_mode(new.theme, Some(window), cx);
        }
        if new.history != old.history
            && let Some(history) = StatementLog::global(cx).read(cx).history()
        {
            history.set_limits(new.history);
        }
    })?;
    preferences_read(cx).map(|v| json!({ "set": path, "preferences": v }))
}

// ---------------------------------------------------------------------------
// Activity and Result history
// ---------------------------------------------------------------------------

pub(super) fn activity_read(args: &Value, cx: &mut AsyncApp) -> Res {
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
    let user_only = args.get("user_only").and_then(Value::as_bool).unwrap_or(false);
    Ok(cx.update(|cx| {
        let log = StatementLog::global(cx).read(cx);
        let (user, all) = log.counts();
        let entries = log.read(0, usize::MAX).entries;
        let shown: Vec<Value> = entries
            .iter()
            .rev()
            .filter(|e| !user_only || e.origin == Origin::User)
            .take(limit)
            .map(|e| {
                json!({
                    "seq": e.seq,
                    "at": e.at.to_rfc3339(),
                    "connection": e.connection,
                    // Run 8: an agent's statement is the agent's, named
                    // as it registered (else its program), never "you".
                    "origin": match (&e.agent, e.origin == Origin::User) {
                        (Some(a), _) => a.agent_name.as_deref().filter(|n| !n.is_empty()).unwrap_or(a.name.as_ref()).to_string(),
                        (None, true) => "you".to_string(),
                        (None, false) => "jnana".to_string(),
                    },
                    "sql": e.sql,
                    "elapsed_ms": e.elapsed.as_secs_f64() * 1000.0,
                    "ok": e.status.is_ok(),
                    "result": match &e.status { Ok(s) | Err(s) => s },
                    "lane": e.lane.map(|l| match l { Lane::Query => "query", Lane::Ui => "ui", Lane::Cancel => "cancel" }),
                    "pid": e.pid,
                    "engine": e.engine.map(|e| format!("{e:?}")),
                })
            })
            .collect();
        json!({ "kept": { "user": user, "all": all }, "show_internal": AppPrefs::global(cx).is_show_internal(), "entries": shown })
    }))
}

fn resolve_history(args: &Value, ws: &Entity<Workspace>, cx: &App) -> Result<Entity<HistoryTab>, String> {
    let w = ws.read(cx);
    match args.get("history") {
        None | Some(Value::Null) => w
            .front_history()
            .or_else(|| w.history_tabs().into_iter().next())
            .ok_or_else(|| "no Result history tab is open".to_string()),
        Some(v) => {
            let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
            w.history_tabs()
                .into_iter()
                .find(|h| Some(h.entity_id().as_u64()) == n || v.as_str().is_some_and(|s| h.read(cx).title().as_ref() == s))
                .ok_or_else(|| format!("no Result history tab {v}"))
        }
    }
}

pub(super) fn history_read(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    cx.update(|cx| {
        let tab = resolve_history(args, &ws, cx)?;
        let h = tab.read(cx);
        let runs = h.runs();
        let run = |i: usize| {
            runs.get(i).map(|r| {
                json!({
                    "id": r.id.0,
                    "at": r.at.to_rfc3339(),
                    "source": format!("{:?}", r.source),
                    "ok": r.ok,
                    "summary": r.summary,
                    "rows": r.rows,
                    "affected": r.affected,
                    "elapsed_ms": r.elapsed.as_secs_f64() * 1000.0,
                    "change": r.change,
                    "error": r.error.as_ref().map(|e| format!("{e:?}")),
                })
            })
        };
        let items: Vec<Value> = h
            .items()
            .iter()
            .take(limit)
            .map(|item| match item {
                TimelineItem::Day(d) => json!({ "item": "day", "label": d }),
                TimelineItem::Group { id, label, sub, open } => json!({ "item": "group", "id": id.0, "label": label, "sub": sub, "open": open }),
                TimelineItem::Run { index, nested } => json!({ "item": "run", "nested": nested, "run": run(*index), "selected": runs.get(*index).map(|r| Some(r.id) == h.selected()) }),
                TimelineItem::More { group, hidden } => json!({ "item": "more", "group": group.0, "hidden": hidden }),
                TimelineItem::Change { older, newer, text } => json!({ "item": "change", "older": older.0, "newer": newer.0, "text": text }),
                TimelineItem::Marker(text) => json!({ "item": "marker", "text": text }),
                TimelineItem::Imported(text) => json!({ "item": "imported", "text": text }),
            })
            .collect();
        let f = h.filters();
        Ok(json!({
            "history": tab.entity_id().as_u64(),
            "title": h.title().to_string(),
            "connection": h.connection().to_string(),
            "sql": h.sql(),
            "loaded": h.is_loaded(),
            "runs": runs.len(),
            "filters": {
                "sources": f.sources.as_ref().map(|s| s.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>()),
                "time": format!("{:?}", f.time),
                "outcome": format!("{:?}", f.outcome),
                "filtered": f.is_filtered(),
            },
            "selected": h.selected().map(|id| id.0),
            "comparing": h.is_comparing(),
            "picking": h.is_picking(),
            "compared": h.compared().map(|(a, b, shape)| json!({ "a": a.0, "b": b.0, "shape": shape.map(|s| s.label()) })),
            "items": items,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_are_named_by_label_or_prefix() {
        assert_eq!(scope_named("queries"), Ok(Scope::Queries));
        assert_eq!(scope_named(&Scope::Tables.label().to_uppercase()), Ok(Scope::Tables));
        if let Some(p) = Scope::Actions.prefix() {
            assert_eq!(scope_named(&p.to_string()), Ok(Scope::Actions));
        }
        assert!(scope_named("nowhere").is_err());
    }

    #[test]
    fn a_preference_is_set_by_its_dotted_path_and_checked() {
        let prefs = Preferences::default();
        let next = set_path(&prefs, "row_limit", json!(500)).unwrap();
        assert_eq!(next.row_limit, 500);
        let next = set_path(&prefs, "sidebar.group_by", json!("object_type")).unwrap();
        assert_eq!(next.sidebar.group_by, jnana_db::SidebarGroup::ObjectType);
        assert!(set_path(&prefs, "row_limit", json!("many")).unwrap_err().contains("not a valid value"));
        assert!(set_path(&prefs, "nope", json!(1)).unwrap_err().contains("no preference nope"));
        assert!(set_path(&prefs, "row_limit.x", json!(1)).unwrap_err().contains("not a section"));
    }
}
