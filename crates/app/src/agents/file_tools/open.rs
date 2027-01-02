//! How a tab comes to be in front for the agent: `open_file` (a file in the
//! connection's Jnana folder, created when new, or an open tab adopted),
//! an untitled tab, and `open_table` with its table-name resolution, and who
//! opened each tab (the user or an agent).
//!
//! Not here: reading, editing, saving or running the file's text (the
//! parent `file_tools.rs`, `run_file.rs`); moving or deleting it
//! (`file_ops.rs`).

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp};
use serde_json::{Value, json};
use uuid::Uuid;

use super::file_ops::file_in;
use super::{RUN_WAIT, begin_step, file_json, file_json_named, finish, jnana_names, name_of, names_json, readable_file, record_names, saw_file, set_queries, show, tab_connection, written_names};
use crate::agent_steps::AgentState;
use crate::agents::errors::{AgentError, Code, bad_args, client_gone, err, still_opening, window_gone};
use crate::agents::tools::{Res, sleep, str_arg};
use crate::agents::{ClientId, Hub, Target};

/// 17l `open_file` with no path: a new untitled query tab on the agent's
/// connection (as ⌘T does), held by the agent. No gate: nothing is read or
/// written. `save_file` later needs a path.
fn open_untitled(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // Live QA (12 Dec): text and name given without a path were dropped and
    // the tab opened empty. Refused before anything opens, never ignored.
    if let Some(arg) = ["text", "name"].into_iter().find(|k| args.get(*k).is_some_and(|v| !v.is_null() && v.as_str() != Some(""))) {
        return Err(bad_args(arg, format!("an untitled tab opens empty: {arg} needs a path")).hint("give path to create a .sql file with this text, or open_file with no text, then edit_file it"));
    }
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let (connection, _) = tab_connection(client, args, cx)?;
    cx.update(|cx| crate::agents::check_hold(client, connection, cx))?;
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let file = cx
        .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_untitled(connection, &agent, window, cx)))
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the tab didn't open (its connection is gone)"))?;
    cx.update(|cx| note_agent_opened(file.entity_id(), cx));
    cx.update(|cx| crate::agents::claim_file(client, &file, cx))?;
    let title = cx.update(|cx| file.read(cx).title().to_string());
    let (step, ix) = begin_step(client, &file, &format!("Opened {title}"), &reason, super::IN_TAB, AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    let mut out = cx.update(|cx| file_json(client, &file, cx));
    out["step"] = json!(step);
    out["path"] = Value::Null;
    out["lines"] = json!(0);
    out["created"] = json!(false);
    Ok(out)
}

/// 17l `open_table`: the table's tab (as the sidebar opens it), held by the
/// agent; table_query, table_read and table_mark then work in it. Gate: the
/// agent's access on the connection.
pub(super) async fn open_table(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let table = str_arg(args, "table").map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| bad_args("table", "table is required: schema.name, or name"))?.to_string();
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    // Every connection is open to agents (16 Dec): reads run, writes ask.
    let (connection, _) = tab_connection(client, args, cx)?;
    cx.update(|cx| crate::agents::check_hold(client, connection, cx))?;
    // A connection not open yet is connected: the agent's call asks for it
    // (the table's schema is read from it).
    let idle = cx.update(|cx| {
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        !registry.waits_for_keychain(connection)
            && (crate::agents::reconnect::reconnects_for_call(registry, connection)
                || !registry.is_lost(connection)
                    && matches!(registry.status(connection), jnana_connections::ConnStatus::Idle | jnana_connections::ConnStatus::Failed(_))
                    && registry.metadata(connection).is_none())
    });
    if idle && let Some(e) = crate::agents::reconnect::connect_for_call(client, connection, &reason, t, cx).await {
        return Err(e);
    }
    // Stuck fix: never a table query on a lost or connecting connection.
    if let Some(answer) = cx.update(|cx| crate::agents::tools::connection_not_connected(connection, json!([{ "table": table, "why": "not connected: nothing was sent" }]), cx)) {
        return Ok(answer);
    }
    // `name` alone is the table in the session's current schema (QA:
    // `"".orders` opened a broken tab); never a guess between schemas.
    let (schema, name) = resolve_table(client, connection, &table, cx).await?;
    // Never a tab on `"".name` (QA pass 2).
    let schema = match schema.trim() {
        "" => cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(default_schema)).unwrap_or_default(),
        s => s.to_string(),
    };
    if schema.is_empty() {
        return Err(bad_args("table", format!("Jnana can't tell which schema {name} is in")).hint("give schema.name"));
    }
    let table = format!("{schema}.{name}");
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let note = cx.update(|cx| crate::agents::table_tools::run_note(client, args, cx));
    // A tab of the table that followed a foreign key, and what it shows.
    let followed = cx.update(|cx| {
        let target = jnana_query::TableTarget::new(schema.clone(), name.clone());
        let tab = ws.read(cx).find_table_tab(connection, &target, cx)?;
        let q = tab.read(cx);
        let shows = q.table_target().filter(|_| q.stop_at() > 0)?;
        Some((tab.entity_id(), format!("{}.{}", shows.schema(), shows.name())))
    });
    let (file, opened_now) = cx
        .update_window(t.window, |_, window, cx| {
            let opened = ws.update(cx, |w, cx| w.open_agent_table(connection, &schema, &name, &agent, window, cx));
            // Its first query is queued, not yet sent: the agent's in
            // Activity.
            if let (Some((file, _)), Some(note)) = (&opened, note) {
                file.update(cx, |f, _| f.set_agent_table_run(note));
            }
            opened
        })
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the table's tab didn't open (its connection is gone)"))?;
    if opened_now {
        cx.update(|cx| note_agent_opened(file.entity_id(), cx));
    }
    cx.update(|cx| crate::agents::claim_file(client, &file, cx))?;
    let (step, ix) = begin_step(client, &file, &format!("Opened {table}"), &reason, "is working in this table. You can filter, sort and edit too.", AgentState::Working(format!("Opening {table}")), cx)?;
    // Its rows show when the table query ends.
    let begun = Instant::now();
    let opened = loop {
        if let Some(o) = cx.update(|cx| file.read(cx).agent_table_opened(cx)) {
            break Some(o);
        }
        if begun.elapsed() > RUN_WAIT {
            break None;
        }
        sleep(cx, Duration::from_millis(50)).await;
    };
    finish(&file, ix, None, cx);
    cx.update(|cx| file.update(cx, |f, _| f.end_agent_table_run()));
    let handle = cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.handle(client, crate::agents::handles::Kind::File, file.entity_id().as_u64())));
    let mut out = json!({ "step": step, "handle": handle, "file": file.entity_id().as_u64() });
    match opened {
        Some(o) => {
            out["table"] = json!(o.table);
            out["rows"] = json!(o.rows);
            out["truncated"] = json!(o.truncated);
            out["columns"] = json!(o.columns);
            if o.truncated {
                out["message"] = json!("Not every row is here: table_read { file, offset } pages what is loaded, and table_query filters or raises limit.");
            }
        }
        None => {
            out["table"] = json!(table);
            out["rows"] = Value::Null;
            out["message"] = json!("The table's tab is open; its rows haven't shown yet. table_read reads them.");
        }
    }
    // Never silently moved, or silently doubled.
    if let Some((was, shows)) = followed {
        let moved = match was == file.entity_id() {
            true => format!("This tab had followed a foreign key to {shows}; it shows {table} again."),
            false => format!("The tab already open on {table} shows {shows}, reached by a foreign key, with work there that stays as it is: this is another tab."),
        };
        let message = out["message"].as_str().map_or_else(|| moved.clone(), |said| format!("{said} {moved}"));
        out["message"] = json!(message);
    }
    out["tab_state"] = cx.update(|cx| crate::agents::table_tools::state_json(client, &file, cx));
    Ok(out)
}

/// `open_table`'s `table` (`schema.name` or `name`) as the catalog has it.
/// A name alone is looked up in the current schema (the agent's terminal's
/// session on that connection; else the engine's default: `public`, the
/// database, the user), then anywhere if only one schema has it. Missing
/// or ambiguous: `bad_args` naming the schemas tried or found, and no tab
/// opens.
async fn resolve_table(client: ClientId, connection: Uuid, table: &str, cx: &mut AsyncApp) -> Result<(String, String), AgentError> {
    let source = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).metadata(connection)).ok_or_else(crate::agents::object_tools::not_connected)?;
    let all = source.list_objects(jnana_db::MetaRequest::now(None)).await.map_err(crate::agents::object_tools::catalog_error)?;
    let current = cx.update(|cx| {
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        let from_session = Hub::try_global(cx)
            .map(|h| h.read(cx).terminals(client))
            .unwrap_or_default()
            .iter()
            .filter(|t| t.read(cx).connection() == connection)
            .find_map(|t| t.read(cx).session_key().and_then(|k| registry.current_schema(k)).map(|s| s.to_string()));
        from_session.or_else(|| registry.profile(connection).map(default_schema))
    });
    let objects: Vec<(String, String)> = all.iter().map(|o| (o.schema.clone(), o.name.clone())).collect();
    pick_table(&objects, table, current.as_deref())
}

/// The schema a name alone means when no session says (Postgres `public`,
/// MariaDB the profile's database, Oracle the user).
pub(crate) fn default_schema(p: &jnana_db::ConnectionProfile) -> String {
    match p.engine {
        jnana_db::Engine::Postgres => "public".to_string(),
        jnana_db::Engine::Oracle => p.user.to_uppercase(),
        _ => p.database.clone(),
    }
}

/// [`resolve_table`]'s choice among `objects` (schema, name).
pub(super) fn pick_table(objects: &[(String, String)], table: &str, current: Option<&str>) -> Result<(String, String), AgentError> {
    let unquote = |s: &str| s.trim().trim_matches('"').to_string();
    let (schema, name) = match table.rsplit_once('.') {
        Some((s, n)) => (Some(unquote(s)), unquote(n)),
        None => (None, unquote(table)),
    };
    let named: Vec<&(String, String)> = objects.iter().filter(|(_, n)| n.eq_ignore_ascii_case(&name)).collect();
    if let Some(schema) = schema {
        return named
            .iter()
            .find(|(s, _)| s.eq_ignore_ascii_case(&schema))
            .map(|(s, n)| (s.clone(), n.clone()))
            .ok_or_else(|| bad_args("table", format!("No table or view {schema}.{name}")).hint("search_objects finds names; give schema.name"));
    }
    if let Some(cur) = current
        && let Some((s, n)) = named.iter().find(|(s, _)| s.eq_ignore_ascii_case(cur))
    {
        return Ok((s.clone(), n.clone()));
    }
    let schemas: Vec<&str> = named.iter().map(|(s, _)| s.as_str()).collect();
    match named.as_slice() {
        [(s, n)] => Ok((s.clone(), n.clone())),
        [] => Err(bad_args("table", format!("No table or view {name} in {}", current.map_or_else(|| "any schema".to_string(), |c| format!("{c} (the current schema) or any other schema"))))
            .hint("search_objects finds names; give schema.name")
            .with(json!({ "schemas_tried": current.map_or_else(|| json!("all"), |c| json!([c, "all"])) }))),
        _ => Err(bad_args("table", format!("{name} is in several schemas ({}), none of them the current one", schemas.join(", ")))
            .hint(format!("give schema.name, e.g. {}.{name}", schemas[0]))
            .with(json!({ "schemas": schemas }))),
    }
}

/// Opens (or creates, with `text`) a file in the connection's Jnana folder.
pub(super) fn open_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    if args.get("file").is_some_and(|f| !f.is_null()) && str_arg(args, "path").is_none() {
        return adopt_file(client, args, t, cx);
    }
    // 17l: no path and no file: a new untitled query tab.
    if str_arg(args, "path").is_none_or(|p| p.trim().is_empty()) {
        return open_untitled(client, args, t, cx);
    }
    let name = str_arg(args, "path").ok_or_else(|| bad_args("path", "\"path\" is required: a file name in the connection's Jnana folder, like fixes/orders.sql"))?.to_string();
    // An earlier session may name its scratch file.
    if let Some(gone) = cx.update(|cx| super::scratch_asked(&name, cx)) {
        return Err(gone);
    }
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    // `connection`, else the agent's terminal's: named one is never ignored.
    let (connection, _) = tab_connection(client, args, cx)?;
    // 14i: before anything is created there.
    cx.update(|cx| crate::agents::check_hold(client, connection, cx))?;
    let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
    let path = file_in(&folder, &name)?;
    let created = !path.exists();
    // `text` for a file that exists is not written: said, never silent.
    let ignored = !created && args.get("text").and_then(Value::as_str).is_some_and(|given| !given.trim().is_empty() && std::fs::read_to_string(&path).is_ok_and(|kept| jnana_scripts::without_bom(&kept).trim_end() != given.trim_end()));
    let engine = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine));
    let mut answers = Vec::new();
    let mut jnana_named: Vec<String> = Vec::new();
    if created {
        let given = args.get("text").and_then(Value::as_str).unwrap_or("");
        // Phase 12: the new file's queries carry the agent's names; 14c:
        // Jnana's for those it left out.
        let mut records: Vec<(String, String, crate::agents::names::NamedBy)> = Vec::new();
        let named = match engine {
            Some(engine) if !given.trim().is_empty() => {
                let filled = crate::agents::names::fill(args, given, engine)?;
                jnana_named = jnana_names(&filled);
                let names = crate::agents::names::only_names(&filled);
                let (named, report) = crate::agents::names::write_into(given, &names, engine);
                answers = report;
                records = written_names(&named, &filled, engine);
                named
            }
            _ => given.to_string(),
        };
        let text = named.as_str();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| err(Code::Internal, format!("couldn't make {}: {e}", dir.display())))?;
        }
        std::fs::write(&path, text).map_err(|e| err(Code::Internal, format!("couldn't create {}: {e}", path.display())))?;
        // Phase 23 (QA Run 23, defect 4): History learns who wrote each
        // name now, as edit_file's and run_file's names are recorded. A
        // name in the text with no record was later stored as the user's.
        record_names(client, connection, engine, &records, cx);
    }
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let open_before: Vec<gpui_kit::EntityId> = cx.update(|cx| ws.read(cx).query_tabs().iter().map(|q| q.entity_id()).collect());
    let file = cx
        .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, &path, window, cx)))
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the file didn't open (its connection is gone)"))?;
    // The user had it open already: still the user's tab, the agent works in it.
    if open_before.contains(&file.entity_id()) {
        cx.update(|cx| note_user_opened(file.entity_id(), cx));
    } else {
        cx.update(|cx| note_agent_opened(file.entity_id(), cx));
    }
    cx.update(|cx| crate::agents::claim_file(client, &file, cx))?;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (title, strip) = if created {
        (format!("Created {file_name}"), jnana_ui::system_keys("created this file. You can type in it too; its edits are undone with ⌘Z.", "created this file. You can type in it too; its edits are undone with Ctrl+Z."))
    } else {
        (format!("Opened {file_name}"), super::IN_FILE)
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, strip, AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    // The file reads in a moment; its text is in the tab once loaded.
    let mut out = cx.update(|cx| file_json_named(client, &file, engine, cx));
    // Not loaded yet: what the user's edits are told against is the file.
    if let Ok(kept) = std::fs::read_to_string(&path) {
        cx.update(|cx| saw_file(&file, jnana_scripts::without_bom(&kept).to_string(), cx));
    }
    out["step"] = json!(step);
    out["created"] = json!(created);
    if !answers.is_empty() {
        out["names"] = names_json(&answers, &jnana_named);
        let listed: Vec<(String, String)> = engine.map(|e| crate::agents::names::listed(&cx.update(|cx| file.read(cx).sql(cx)), e, None)).unwrap_or_default();
        set_queries(&file, ix, listed, cx);
    }
    if ignored {
        out["message"] = json!(TEXT_NOT_WRITTEN);
    }
    Ok(out)
}

/// What `open_file` says when the `text` it was given wasn't written.
const TEXT_NOT_WRITTEN: &str = "The file already exists, so your text was NOT written: it keeps the text shown. Change it with edit_file.";

/// Tabs the user (or Jnana) opened that an agent works in, and tabs an agent
/// opened: list_tabs keeps saying who opened each, also after a release and
/// a reopen.
#[derive(Default)]
struct UserOpened {
    users: std::collections::HashSet<gpui_kit::EntityId>,
    agents: std::collections::HashSet<gpui_kit::EntityId>,
}
impl gpui_kit::Global for UserOpened {}

fn note_user_opened(id: gpui_kit::EntityId, cx: &mut gpui_kit::App) {
    let opened = cx.default_global::<UserOpened>();
    if !opened.agents.contains(&id) {
        opened.users.insert(id);
    }
}

pub(in crate::agents) fn note_agent_opened(id: gpui_kit::EntityId, cx: &mut gpui_kit::App) {
    cx.default_global::<UserOpened>().agents.insert(id);
}

/// Whether an agent's tool opened tab `id`.
pub(in crate::agents) fn opened_by_an_agent(id: gpui_kit::EntityId, cx: &gpui_kit::App) -> bool {
    cx.try_global::<UserOpened>().is_some_and(|u| u.agents.contains(&id))
}

/// Whether tab `id` was opened by the user (or Jnana), not by an agent.
pub(in crate::agents) fn opened_by_user(id: gpui_kit::EntityId, cx: &gpui_kit::App) -> bool {
    cx.try_global::<UserOpened>().is_some_and(|u| u.users.contains(&id))
}

/// An open tab (a file or a table tab) on a connection in agent
/// mode becomes one the agent works in: in front, with its strip.
fn adopt_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = readable_file(client, args, t, cx)?;
    show(&file, t, cx)?;
    // Opened by the user: it stays theirs in list_tabs.
    cx.update(|cx| note_user_opened(file.entity_id(), cx));
    cx.update(|cx| crate::agents::claim_file(client, &file, cx))?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&file, cx));
    let (step, ix) = begin_step(client, &file, &format!("Opened {name}"), &reason, super::IN_TAB, AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    let mut out = cx.update(|cx| file_json(client, &file, cx));
    out["step"] = json!(step);
    if str_arg(args, "text").is_some_and(|t| !t.trim().is_empty()) {
        out["message"] = json!(TEXT_NOT_WRITTEN);
    }
    Ok(out)
}
