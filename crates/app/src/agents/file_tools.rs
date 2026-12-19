//! The agent and the user in one file (phase 9b, docs/PHASE9.md, boards
//! "The agent opens a file" and "Editing a file together"): `open_file`
//! opens (or creates) a `.sql` file in the connection's Jnana folder, in a
//! query tab in front with the agent's strip; `read_file` reads any open
//! file, the user's too, unsaved text included; `edit_file` replaces
//! lines through the editor (one ⌘Z undoes it, the user's cursor stays);
//! `save_file` saves; `run_file` runs the file or one statement as the
//! user's ⌘⇧↵ would (its writes ask on the card; not on a read-only
//! connection). Each is a step.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use super::access::AgentAccess;
use jnana_query::{QueryTab, SaveOutcome, TextFormat, Tone};
use jnana_terminal::RunBy;
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{AgentError, Code, bad_args, busy, client_gone, err, still_opening, window_gone};
use super::prompts::Registered;
use super::tools::{Res, own_terminal, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentState, AgentSteps, Entry};

pub const TOOLS: [&str; 10] =
    ["open_file", "read_file", "edit_file", "save_file", "run_file", "release_file", "open_table", "delete_file", "move_file", "rename_file"];

/// How long `run_file` waits for the run by default.
const RUN_WAIT: Duration = Duration::from_secs(30);
/// How long what the agent is about to change or run shows, selected,
/// before it does.
const LOOK: Duration = Duration::from_millis(350);
/// Rows of each result `run_file` returns.
const RESULT_ROWS: usize = 50;

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    Some(match tool {
        "open_file" => open_file(client, args, t, cx),
        "read_file" => read_file(client, args, t, cx),
        "edit_file" => edit_file(client, args, t, cx).await,
        "save_file" => save_file(client, args, t, cx),
        "run_file" => run_file(client, args, t, cx).await,
        "release_file" => release_file(client, args, cx),
        "open_table" => open_table(client, args, t, cx).await,
        "delete_file" => delete_file(client, args, t, cx).await,
        "move_file" => move_or_rename(client, args, t, Change::Move, cx),
        "rename_file" => move_or_rename(client, args, t, Change::Rename, cx),
        _ => return None,
    })
}

/// The connection a tab tool works on: `connection` (name or id), else
/// that of the agent's terminal.
fn tab_connection(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Result<(Uuid, AgentAccess), AgentError> {
    cx.update(|cx| match str_arg(args, "connection") {
        Some(c) => super::tools::resolve_connection(c, cx).map(|(p, a)| (p.id, a)),
        None => {
            let tab = own_terminal(client, args, cx).map_err(|_| bad_args("connection", "connection is required when you have no terminal open: a name or id from list_connections"))?;
            let connection = tab.read(cx).connection();
            super::tools::resolve_connection(&connection.to_string(), cx).map(|(p, a)| (p.id, a))
        }
    })
}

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
    cx.update(|cx| super::check_hold(client, connection, cx))?;
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let file = cx
        .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_untitled(connection, &agent, window, cx)))
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the tab didn't open (its connection is gone)"))?;
    cx.update(|cx| super::claim_file(client, &file, cx))?;
    let title = cx.update(|cx| file.read(cx).title().to_string());
    let (step, ix) = begin_step(client, &file, &format!("Opened {title}"), &reason, "is working in this tab with you. Its edits are undone with ⌘Z.", AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    let mut out = cx.update(|cx| file_json(client, &file, cx));
    out["step"] = json!(step);
    out["path"] = Value::Null;
    out["lines"] = json!(0);
    out["created"] = json!(false);
    Ok(out)
}

/// 17l `open_table`: the table's tab (as the sidebar opens it), held by the
/// agent; table_query, table_read, table_mark and table_edit then work in
/// it. Gate: the agent's access on the connection.
async fn open_table(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let table = str_arg(args, "table").map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| bad_args("table", "table is required: schema.name, or name"))?.to_string();
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    // Every connection is open to agents (16 Dec): reads run, writes ask.
    let (connection, _) = tab_connection(client, args, cx)?;
    cx.update(|cx| super::check_hold(client, connection, cx))?;
    // Stuck fix: never a table query on a lost or connecting connection.
    if let Some(answer) = cx.update(|cx| super::tools::connection_not_connected(connection, json!([{ "table": table, "why": "not connected: nothing was sent" }]), cx)) {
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
    let (file, _opened) = cx
        .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_table(connection, &schema, &name, &agent, window, cx)))
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the table's tab didn't open (its connection is gone)"))?;
    cx.update(|cx| super::claim_file(client, &file, cx))?;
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
    let handle = cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.handle(client, super::handles::Kind::File, file.entity_id().as_u64())));
    let mut out = json!({ "step": step, "handle": handle, "file": file.entity_id().as_u64() });
    match opened {
        Some(o) => {
            out["table"] = json!(o.table);
            out["rows"] = json!(o.rows);
            out["truncated"] = json!(o.truncated);
            out["columns"] = json!(o.columns);
        }
        None => {
            out["table"] = json!(table);
            out["rows"] = Value::Null;
            out["message"] = json!("The table's tab is open; its rows haven't shown yet. table_read reads them.");
        }
    }
    Ok(out)
}

/// `open_table`'s `table` (`schema.name` or `name`) as the catalog has it.
/// A name alone is looked up in the current schema (the agent's terminal's
/// session on that connection; else the engine's default: `public`, the
/// database, the user), then anywhere if only one schema has it. Missing
/// or ambiguous: `bad_args` naming the schemas tried or found, and no tab
/// opens.
async fn resolve_table(client: ClientId, connection: Uuid, table: &str, cx: &mut AsyncApp) -> Result<(String, String), AgentError> {
    let source = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).metadata(connection)).ok_or_else(super::object_tools::not_connected)?;
    let all = source.list_objects(jnana_db::MetaRequest::now(None)).await.map_err(super::object_tools::catalog_error)?;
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
fn pick_table(objects: &[(String, String)], table: &str, current: Option<&str>) -> Result<(String, String), AgentError> {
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

/// 17l `delete_file`: asks the user, like a write, in the file's tab (opened
/// to ask when it isn't open): Don't delete (focused; Esc) or Delete, which
/// moves it to the system Trash. Always allow never covers it.
async fn delete_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(120_000));
    // The file: one of its tabs, or a path in the connection's Jnana folder.
    let file = match str_arg(args, "path") {
        Some(name) if args.get("file").is_none_or(Value::is_null) => {
            let terminal = cx.update(|cx| own_terminal(client, args, cx))?;
            let connection: Uuid = cx.update(|cx| terminal.read(cx).connection());
            cx.update(|cx| super::check_hold(client, connection, cx))?;
            let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
            let path = file_in(&folder, name)?;
            if !path.exists() {
                return Err(err(Code::NoFile, format!("{name} doesn't exist in the connection's Jnana folder")));
            }
            let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
            cx.update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, &path, window, cx)))
                .map_err(window_gone)?
                .ok_or_else(|| err(Code::Disconnected, "the file didn't open (its connection is gone)"))?
        }
        _ => readable_file(client, args, t, cx)?,
    };
    show(&file, t, cx)?;
    let (agent, label) = cx.update(|cx| {
        let h = Hub::global(cx).read(cx);
        (h.client_name(client).unwrap_or_default(), h.agent_label(client).unwrap_or_default())
    });
    let (shown, connection) = cx.update(|cx| {
        let tab = file.read(cx);
        let path = tab.file_path().map(Path::to_path_buf);
        let connection = tab.connection(cx);
        let shown = match (&path, connection) {
            (Some(p), Some(c)) => {
                let folder = crate::scripts::jnana_folder(c, cx);
                p.strip_prefix(&folder).unwrap_or(p).display().to_string()
            }
            (Some(p), None) => p.display().to_string(),
            _ => String::new(),
        };
        (shown, connection)
    });
    if let Some(c) = connection {
        cx.update(|cx| super::check_hold(client, c, cx))?;
    }
    let (tx, rx) = futures::channel::oneshot::channel::<jnana_query::DeleteAnswer>();
    let asked = cx
        .update_window(t.window, |_, window, cx| {
            file.update(cx, |f, cx| {
                f.ask_delete(&label, &shown, &reason, move |answer, _| {
                    let _ = tx.send(answer);
                }, window, cx)
            })
        })
        .map_err(window_gone)?;
    if let Err(refusal) = asked {
        let code = match refusal.code() {
            "unsaved_changes" => Code::UnsavedChanges,
            "no_file" => Code::NoFile,
            _ => Code::Busy,
        };
        return Err(err(code, refusal.message()));
    }
    let file_name = Path::new(&shown).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| shown.clone());
    let waiting = AgentState::Waiting(format!("Wants to delete {file_name}"));
    let (step, ix) = begin_step(client, &file, &format!("Wants to delete {file_name}"), &reason, "wants to delete this file. Delete or Don't delete.", waiting, cx)?;
    let _ = agent;
    // Waits as for a write; a tab closed while asking is no answer.
    let answer = {
        let mut rx = rx;
        let begun = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(Some(a)) => break a,
                Ok(None) => {}
                Err(_) => break jnana_query::DeleteAnswer::NoAnswer,
            }
            if begun.elapsed() > wait {
                cx.update(|cx| file.update(cx, |f, cx| f.cancel_delete_ask(cx)));
                break rx.try_recv().ok().flatten().unwrap_or(jnana_query::DeleteAnswer::NoAnswer);
            }
            sleep(cx, Duration::from_millis(50)).await;
        }
    };
    let status = answer.status();
    // The page says it in words ("No answer", not "No_answer"); the agent
    // gets the status. Lower case: the page matches "declined".
    finish(&file, ix, Some(answer.words().to_lowercase()), cx);
    let mut out = json!({ "step": step, "status": status, "path": shown });
    if let jnana_query::DeleteAnswer::Failed(why) = &answer {
        out["error"] = json!(why);
    }
    Ok(out)
}

/// What `move_file` and `rename_file` change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Move,
    Rename,
}

/// Phase 23 `move_file { file | path, folder }` and `rename_file { file |
/// path, new_name }`: what the user's Move to… and Rename in Scripts do,
/// and refused where those refuse, plus where only an agent is refused:
/// outside the connection's Jnana folder, a name already taken there, a
/// file another agent works in, a file that is running. The file shows in
/// its tab, in front, and the change is a step there; open tabs follow it.
fn move_or_rename(client: ClientId, args: &Value, t: &Target, change: Change, cx: &mut AsyncApp) -> Res {
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let (arg, what) = match change {
        Change::Move => ("folder", "\"folder\" is required: a folder in the connection's Jnana folder, like reports/daily (\"\" for the Jnana folder itself)"),
        Change::Rename => ("new_name", "\"new_name\" is required: the file's new name, like weekly_totals.sql (.sql is added when you leave it out)"),
    };
    let target = args.get(arg).and_then(Value::as_str).map(str::trim).map(str::to_string).ok_or_else(|| bad_args(arg, what))?;
    // The file: a path in the Jnana folder, or one of the open tabs.
    let (from, connection, open) = match str_arg(args, "path") {
        Some(name) if args.get("file").is_none_or(Value::is_null) => {
            let (connection, _) = tab_connection(client, args, cx)?;
            let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
            let path = file_in(&folder, name)?;
            if !path.is_file() {
                return Err(err(Code::NoFile, format!("{name} doesn't exist in the connection's Jnana folder")));
            }
            (path, connection, None)
        }
        _ => {
            let file = readable_file(client, args, t, cx)?;
            let (path, connection) = cx.update(|cx| (file.read(cx).file_path().map(Path::to_path_buf), file.read(cx).connection(cx)));
            let path = path.ok_or_else(|| err(Code::NoFile, "this tab has no file yet: save_file it with a path first"))?;
            (path, connection.ok_or_else(file_connection_gone)?, Some(file))
        }
    };
    cx.update(|cx| super::check_hold(client, connection, cx))?;
    let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
    let shown = |p: &Path| p.strip_prefix(&folder).unwrap_or(p).display().to_string();
    if !jnana_scripts::paths::is_inside(&from, &folder) {
        return Err(bad_args("file", format!("{} is outside the connection's Jnana folder ({}); the user can move it from Scripts", from.display(), folder.display())));
    }
    if jnana_scripts::read_table_header(&from).is_some() {
        return Err(bad_args("file", format!("{} is a table tab's script: it stays where its table's tab finds it", shown(&from))));
    }
    if let Some(other) = cx.update(|cx| Hub::global(cx).read(cx).file_held_by_other(client, &from, cx)) {
        return Err(err(Code::NotYours, format!("{other} is working in {}; it can be moved or renamed once {other} releases it", shown(&from))));
    }
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let tabs: Vec<Entity<QueryTab>> =
        cx.update(|cx| ws.read(cx).all_query_tabs().into_iter().filter(|q| q.read(cx).file_path().is_some_and(|p| p == from)).collect());
    if cx.update(|cx| tabs.iter().any(|q| q.read(cx).is_running())) {
        return Err(busy("the file is running; wait for it (or stop it) before moving or renaming it"));
    }
    // Where it goes, checked before anything shows.
    let dir = match change {
        Change::Move => {
            let rel = Path::new(target.trim_matches('/'));
            if rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
                return Err(bad_args("folder", format!("\"{target}\" isn't a folder inside the Jnana folder")));
            }
            let dir = folder.join(rel);
            if from.parent().is_some_and(|p| jnana_scripts::paths::same_path(p, &dir)) {
                return Err(bad_args("folder", format!("{} is already in {}", shown(&from), if dir == folder { "the Jnana folder".to_string() } else { shown(&dir) })));
            }
            if let Some(n) = from.file_name()
                && dir.join(n).exists()
            {
                return Err(bad_args("folder", format!("“{}” already exists in {}", n.to_string_lossy(), shown(&dir))));
            }
            Some(dir)
        }
        Change::Rename => {
            let new = jnana_scripts::paths::script_file_name(&target).ok_or_else(|| bad_args("new_name", "give a file name without slashes"))?;
            let to = from.with_file_name(&new);
            let case_only = to != from && to.to_string_lossy().to_lowercase() == from.to_string_lossy().to_lowercase();
            if to == from {
                return Err(bad_args("new_name", format!("{} already has that name", shown(&from))));
            }
            if to.exists() && !case_only {
                return Err(bad_args("new_name", format!("“{new}” already exists in this folder")));
            }
            None
        }
    };
    // The file in front, in its tab (opened to show the change when it
    // isn't open): the agent never works out of sight.
    let file = match open.or_else(|| tabs.first().cloned()) {
        Some(file) => file,
        None => cx
            .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, &from, window, cx)))
            .map_err(window_gone)?
            .ok_or_else(|| err(Code::Disconnected, "the file didn't open (its connection is gone)"))?,
    };
    show(&file, t, cx)?;
    let mine = cx.update(|cx| Hub::global(cx).read(cx).files(client).iter().any(|f| f.entity_id() == file.entity_id()));
    let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let title = match (&dir, change) {
        (Some(dir), _) => format!("Moved {name} to {}", if *dir == folder { "the Jnana folder".to_string() } else { shown(dir) }),
        (None, _) => format!("Renamed {name} to {}", jnana_scripts::paths::script_file_name(&target).unwrap_or_else(|| target.clone())),
    };
    let strip = match change {
        Change::Move => "is moving this file.",
        Change::Rename => "is renaming this file.",
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, strip, AgentState::Working(title.clone()), cx)?;
    let mut created_folder = false;
    let done = match &dir {
        Some(dir) => {
            if !dir.exists() {
                // As the picker's New folder… does.
                created_folder = std::fs::create_dir_all(dir).is_ok();
            }
            jnana_scripts::move_script(&from, dir)
        }
        None => jnana_scripts::rename_script(&from, &target),
    };
    let to = match done {
        Ok(to) => to,
        Err(why) => {
            finish(&file, ix, Some(format!("not {}: {why}", if change == Change::Move { "moved" } else { "renamed" })), cx);
            if mine { calm_strip(client, &file, step, cx) } else { cx.update(|cx| file.update(cx, |f, cx| f.set_agent_strip(None, cx))) }
            return Err(bad_args(arg, why).with(json!({ "step": step })));
        }
    };
    // Every Scripts view shows it there; its tabs follow; a session that
    // keeps it to resume keeps its new path.
    cx.update(|cx| {
        jnana_scripts::note_renamed(&from, &to, cx);
        ws.update(cx, |w, cx| w.file_renamed(&from, &to, cx));
        Hub::global(cx).update(cx, |h, _| h.file_moved(&from, &to));
    });
    finish(&file, ix, Some(if change == Change::Move { "moved".into() } else { "renamed".into() }), cx);
    if mine {
        calm_strip(client, &file, step, cx);
    } else {
        // The user's tab: the step stays in Activity, the strip goes.
        cx.update(|cx| file.update(cx, |f, cx| f.set_agent_strip(None, cx)));
    }
    let handle = cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.handle(client, super::handles::Kind::File, file.entity_id().as_u64())));
    let mut out = json!({
        "step": step,
        "status": if change == Change::Move { "moved" } else { "renamed" },
        "from": shown(&from),
        "to": shown(&to),
        "path": to.display().to_string(),
        "handle": handle,
        "file": file.entity_id().as_u64(),
    });
    if created_folder {
        out["created_folder"] = json!(true);
    }
    Ok(out)
}

/// `name` inside `folder`: relative, no `..`, ending in `.sql`. An absolute
/// path is taken only inside the folder.
fn file_in(folder: &Path, name: &str) -> Result<PathBuf, AgentError> {
    let given = Path::new(name);
    let rel = if given.is_absolute() {
        given.strip_prefix(folder).map_err(|_| bad_args("path", format!("{name} is outside the connection's Jnana folder ({}); give a name inside it", folder.display())))?
    } else {
        given
    };
    if rel.as_os_str().is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(bad_args("path", format!("\"{name}\" isn't a file name inside the Jnana folder")));
    }
    let mut path = folder.join(rel);
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("sql")) {
        path.as_mut_os_string().push(".sql");
    }
    Ok(path)
}

/// `args["file"]` as an id, a path or a title, among `tabs`; the last of
/// `tabs` when absent.
fn pick(client: ClientId, tabs: Vec<Entity<QueryTab>>, args: &Value, cx: &gpui_kit::App) -> Option<Entity<QueryTab>> {
    let key = match args.get("file") {
        None | Some(Value::Null) => return tabs.last().cloned(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return None,
    };
    // 14g: f1, f2… as well.
    let by_handle = Hub::global(cx).read(cx).resolve_handle(client, super::handles::Kind::File, &key);
    tabs.into_iter().find(|q| {
        let tab = q.read(cx);
        by_handle == Some(q.entity_id().as_u64())
            || q.entity_id().as_u64().to_string() == key
            || tab.file_path().is_some_and(|p| p.to_string_lossy() == key || p.file_name().is_some_and(|n| n.to_string_lossy() == key))
            || tab.title().as_ref() == key
    })
}

/// A file the agent opened (it may edit, save and run those).
fn own_file(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    cx.update(|cx| {
        let mine = Hub::global(cx).read(cx).files(client);
        if mine.is_empty() {
            return Err(err(Code::NoFile, "you have no file open; call open_file first"));
        }
        pick(client, mine, args, cx).ok_or_else(|| err(Code::NoFile, "no file of yours by that id, path or title; open_file opens one (the user's too)"))
    })
}

/// A file the agent may read: its own, or any the user has open (board AN).
pub(super) fn readable_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    cx.update(|cx| {
        let mut tabs = ws.read(cx).shared_files(cx);
        // The agent's own last, so they win without a "file".
        let mine = Hub::global(cx).read(cx).files(client);
        tabs.retain(|q| !mine.contains(q));
        tabs.extend(mine);
        pick(client, tabs, args, cx).ok_or_else(|| err(Code::NoFile, "no open file by that id, path or title (see list_tabs; the user may have closed it)"))
    })
}

/// Brings the file's tab to the front: the agent never works out of sight.
pub(super) fn show(file: &Entity<QueryTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    cx.update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.show_agent_file(file, window, cx))).map_err(window_gone)
}

/// The file's connection was closed or removed.
fn file_connection_gone() -> AgentError {
    err(Code::Disconnected, "the file's connection is gone")
}

/// A step about a file: its number and Activity entry, and the file's strip
/// names it.
pub(super) fn begin_step(client: ClientId, file: &Entity<QueryTab>, title: &str, reason: &str, strip: &str, state: AgentState, cx: &mut AsyncApp) -> Result<(u32, usize), AgentError> {
    cx.update(|cx| {
        let connection = file.read(cx).connection(cx).ok_or_else(file_connection_gone)?;
        let agent = Hub::global(cx).read(cx).client_name(client).ok_or_else(client_gone)?;
        let (step, ix) = AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(connection, &agent, cx);
            s.arrive(connection, cx);
            let step = s.next_step(connection);
            let entry = Entry { step: Some(step), by: RunBy::Agent, actor: Some(agent.clone()), title: title.to_string(), reason: reason.to_string(), file: Some(file.downgrade()), ..Entry::default() };
            let ix = s.push(connection, entry, cx);
            s.set_state(connection, state, cx);
            (step, ix)
        });
        // The strip says the registered name; the record keeps the program.
        let shown = Hub::global(cx).read(cx).agent_label(client).unwrap_or_else(|| agent.clone());
        file.update(cx, |f, cx| f.set_agent_strip(Some((&shown, Some(step), strip)), cx));
        Ok((step, ix))
    })
}

pub(super) fn finish(file: &Entity<QueryTab>, ix: usize, outcome: Option<String>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(connection) = file.read(cx).connection(cx) else { return };
        AgentSteps::global(cx).update(cx, |s, cx| {
            if outcome.is_some() {
                s.update(connection, ix, |e| e.outcome = outcome, cx);
            }
            s.set_state(connection, AgentState::Idle, cx);
        });
    });
}

/// A run_file step that answered while its statements still ran ("still
/// running") is settled when the tab's run ends: stopped, failed or done.
/// Its word was written once, at the answer, so the step's spinner in the
/// Agent panel never stopped (QA run 24, q24-d6). Only that step, only
/// once, and only while it still says it is running: a later run in the
/// tab is that run's own step.
///
/// The same for a step that answered while its file still waited for the
/// connection ("waiting for the connection"): it settles once the tab
/// neither waits nor runs. A connect that failed has no tab change event of
/// its own, so that wait is followed by the tab's notifications too.
fn settle_when_ended(file: &Entity<QueryTab>, ix: usize, after: u64, slow: Option<String>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(connection) = file.read(cx).connection(cx) else { return };
        let end = Settle { tab: file.entity_id().as_u64(), connection, ix, after, slow };
        let busy = |f: &QueryTab| f.is_running() || f.is_waiting_for_connection();
        if !busy(file.read(cx)) {
            end.settle(couldnt_connect(file.read(cx)), cx);
            return;
        }
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let (on_end, on_notify, on_close) = (end.clone(), end.clone(), end);
        let (seen, seen_notify, seen_close) = (done.clone(), done.clone(), done);
        cx.subscribe(file, move |file, e: &jnana_query::QueryTabEvent, cx| {
            if seen.get() || !matches!(e, jnana_query::QueryTabEvent::RunningChanged) || busy(file.read(cx)) {
                return;
            }
            seen.set(true);
            on_end.settle(couldnt_connect(file.read(cx)), cx);
        })
        .detach();
        if file.read(cx).is_waiting_for_connection() {
            cx.observe(file, move |file, cx| {
                if seen_notify.get() || busy(file.read(cx)) {
                    return;
                }
                seen_notify.set(true);
                on_notify.settle(couldnt_connect(file.read(cx)), cx);
            })
            .detach();
        }
        // The tab closed before its run said it ended: settle on what was
        // logged, which may be nothing (then "outcome unknown").
        cx.observe_release(file, move |_, cx| {
            if !seen_close.replace(true) {
                on_close.settle(false, cx);
            }
        })
        .detach();
    });
}

/// Whether the tab says Jnana couldn't connect: its connect row with the
/// driver's error (`show_driver_problem`), not "Reconnecting…".
fn couldnt_connect(f: &QueryTab) -> bool {
    f.messages().iter().any(|m| m.tone == Tone::Error) && f.not_sent_notes().iter().any(|n| n.key == "connect" && !n.not_run)
}

/// What [`settle_when_ended`] needs to settle one step.
#[derive(Clone)]
struct Settle {
    /// The tab's id, as its Activity rows carry it.
    tab: u64,
    connection: Uuid,
    /// The step's entry.
    ix: usize,
    /// The log's last seq before the run began.
    after: u64,
    /// The statement still running when the answer went.
    slow: Option<String>,
}

impl Settle {
    /// The word the step ends on, from the tab's statements logged since
    /// the run began: a stop first (a cancel ends the statement with the
    /// server's cancel error, which is no failure), then an error, and
    /// "done" only when the statement that was still running is among
    /// them. With no such evidence (the tab closed, the session was lost
    /// and nothing was logged) it claims nothing: "outcome unknown", which
    /// still ends the spinner.
    /// `couldnt_connect`: the tab says Jnana couldn't connect, which with
    /// nothing logged is the word ("couldn't connect"), not "unknown".
    fn settle(&self, couldnt_connect: bool, cx: &mut gpui_kit::App) {
        let ended: Vec<jnana_db::ActivityEntry> = jnana_connections::StatementLog::try_global(cx)
            .map(|l| l.read(cx).activity().since(self.after).into_iter().filter(|e| e.tab == Some(self.tab)).collect())
            .unwrap_or_default();
        // The logged SQL may carry the statement's name line, or lack its
        // trailing semicolon, so a row containing the statement counts.
        // (Never the other way: a guard's short "ROLLBACK" would match.)
        let slow_ended = self
            .slow
            .as_deref()
            .map(|s| s.trim().trim_end_matches(';').trim())
            .filter(|s| !s.is_empty())
            .is_some_and(|s| ended.iter().any(|e| e.sql.contains(s)));
        let outcome = if ended.iter().any(|e| e.cancelled_by.is_some() || jnana_activity::groups::cancelled(e)) {
            "stopped"
        } else if ended.iter().any(|e| e.status.is_err()) {
            "failed"
        } else if slow_ended {
            "done"
        } else if ended.is_empty() && couldnt_connect {
            "couldn't connect"
        } else {
            "outcome unknown"
        };
        let (connection, ix) = (self.connection, self.ix);
        let Some(steps) = AgentSteps::try_global(cx) else { return };
        steps.update(cx, |s, cx| {
            if s.entries(connection).get(ix).is_some_and(|e| matches!(e.outcome.as_deref(), Some("still running" | WAITING_OUTCOME))) {
                s.update(connection, ix, |e| e.outcome = Some(outcome.to_string()), cx);
            }
        });
    }
}

/// The queries a file step touched, listed under its action (board
/// AgentActivity).
fn set_queries(file: &Entity<QueryTab>, ix: usize, queries: Vec<(String, String)>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(connection) = file.read(cx).connection(cx) else { return };
        AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.queries = queries, cx));
    });
}

/// The engine of the file's connection.
fn engine_of(file: &Entity<QueryTab>, cx: &mut AsyncApp) -> Option<jnana_db::Engine> {
    cx.update(|cx| {
        let connection = file.read(cx).connection(cx)?;
        jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine)
    })
}

/// Byte offset of the start of 1-based `line` in `text` (its end when the
/// text has fewer lines).
fn line_offset(text: &str, line: usize) -> usize {
    text.split_inclusive('\n').take(line.saturating_sub(1)).map(str::len).sum()
}

/// The agent names the statements starting at `starts` (bytes in the
/// file's text now), last first so earlier offsets hold: each answer is
/// (name, what happened). Phase 23 (QA Run 23, defect 4): History records
/// each name's author as the agent is told it: the names in `jnana` (those
/// Jnana generated for statements the agent left unnamed) as Jnana's, the
/// rest as the agent's, by its registered name `agent`.
fn name_statements(file: &Entity<QueryTab>, starts: &[(usize, String)], agent: &str, jnana: &[String], t: &Target, cx: &mut AsyncApp) -> Result<Vec<(String, &'static str)>, AgentError> {
    let mut out = Vec::with_capacity(starts.len());
    for (start, name) in starts.iter().rev() {
        let by = name_author(name, agent, jnana);
        let outcome = cx
            .update_window(t.window, |_, window, cx| file.update(cx, |f, cx| f.name_statement_by(*start, name, by, window, cx)))
            .map_err(window_gone)?;
        out.push((name.clone(), super::names::outcome_word(&outcome)));
    }
    out.reverse();
    Ok(out)
}

/// Who History records as the author of `name`: Jnana for a name it
/// generated (`jnana`), else the agent `agent` that gave it.
fn name_author(name: &str, agent: &str, jnana: &[String]) -> jnana_db::history::NamedBy {
    if jnana.iter().any(|n| n == name) { jnana_db::history::NamedBy::Jnana } else { jnana_db::history::NamedBy::Agent(agent.to_string()) }
}

/// The names in a new file's `text` as `fill` gave them: (statement SQL,
/// name, who named it), for History. A name the agent wrote in its text
/// itself is the agent's.
fn written_names(text: &str, filled: &[(String, super::names::NamedBy)], engine: jnana_db::Engine) -> Vec<(String, String, super::names::NamedBy)> {
    super::names::nameable(text, engine)
        .into_iter()
        .filter_map(|r| match jnana_db::names::above(text, r.start, engine).0 {
            jnana_db::names::Above::Jnana(name) => {
                let name = super::names::clean(&name);
                let by = filled.iter().find(|(n, _)| *n == name).map_or(super::names::NamedBy::Agent, |(_, by)| *by);
                Some((text.get(r).unwrap_or_default().to_string(), name, by))
            }
            _ => None,
        })
        .collect()
}

/// Records who wrote each of `names` (statement SQL, name, by) on
/// `connection`, by the agent's registered name: History then stores the
/// same author with every run of those statements as the agent was told.
fn record_names(client: ClientId, connection: Uuid, engine: Option<jnana_db::Engine>, names: &[(String, String, super::names::NamedBy)], cx: &mut AsyncApp) {
    if names.is_empty() {
        return;
    }
    cx.update(|cx| {
        let Some(history) = jnana_connections::StatementLog::global(cx).read(cx).history() else { return };
        let agent = Hub::global(cx).read(cx).agent_label(client).unwrap_or_default();
        for (sql, name, by) in names {
            let by = match by {
                super::names::NamedBy::Agent => jnana_db::history::NamedBy::Agent(agent.clone()),
                super::names::NamedBy::Jnana => jnana_db::history::NamedBy::Jnana,
            };
            history.record_name(connection, engine, sql, name, by);
        }
    });
}

/// Waits until History has written what is queued (the names an agent just
/// wrote), so a run that reads who named each statement reads them.
async fn names_landed(cx: &mut AsyncApp) {
    let Some(history) = cx.update(|cx| jnana_connections::StatementLog::global(cx).read(cx).history()) else { return };
    cx.background_spawn(async move { history.flush() }).await;
}

/// The names Jnana generated among `named`.
fn jnana_names(named: &[(String, super::names::NamedBy)]) -> Vec<String> {
    named.iter().filter(|(_, by)| *by == super::names::NamedBy::Jnana).map(|(n, _)| n.clone()).collect()
}

/// What happened to each name; `jnana`: the names Jnana generated (14c),
/// which say `named_by: jnana`.
fn names_json(answers: &[(String, &'static str)], jnana: &[String]) -> Value {
    json!(answers
        .iter()
        .map(|(name, result)| json!({ "name": name, "result": result, "named_by": if jnana.contains(name) { "jnana" } else { "agent" } }))
        .collect::<Vec<_>>())
}

/// Back to the resting strip once the step is done.
pub(super) fn calm_strip(client: ClientId, file: &Entity<QueryTab>, step: u32, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(agent) = Hub::global(cx).read(cx).agent_label(client) else { return };
        file.update(cx, |f, cx| f.set_agent_strip(Some((&agent, Some(step), "is working in this file with you. Its edits are undone with ⌘Z.")), cx));
    });
}

pub(super) fn name_of(file: &Entity<QueryTab>, cx: &gpui_kit::App) -> String {
    let tab = file.read(cx);
    tab.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tab.title().to_string())
}

fn file_json(client: ClientId, file: &Entity<QueryTab>, cx: &mut gpui_kit::App) -> Value {
    // 14g: its short handle (f1…); "file" stays the numeric id for one release.
    let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, super::handles::Kind::File, file.entity_id().as_u64()));
    let tab = file.read(cx);
    json!({
        "handle": handle,
        "file": file.entity_id().as_u64(),
        "path": tab.file_path().map(|p| p.display().to_string()),
        "title": tab.title().to_string(),
        "unsaved": tab.is_unsaved(cx),
        // Autosave's write is waiting (debounce) or being written: unsaved
        // for a moment, not "not saved" (live Oracle retest).
        "saving": saving(tab, cx),
        "lines": tab.sql(cx).lines().count(),
        "statements": tab.statement_count(),
        "text": tab.numbered_text(cx),
        "version": text_version(&tab.sql(cx)),
    })
}

/// [`file_json`] with each statement's name (Phase 12): `queries` holds
/// its number, line, name (`null` without a `-- jnana:` comment) and label
/// ("Query N" for one without a name, as the Scripts tree shows it).
fn file_json_named(client: ClientId, file: &Entity<QueryTab>, engine: Option<jnana_db::Engine>, cx: &mut gpui_kit::App) -> Value {
    let mut out = file_json(client, file, cx);
    if let Some(engine) = engine {
        out["queries"] = json!(super::names::file_queries(&file.read(cx).sql(cx), engine));
    }
    out
}

/// Opens (or creates, with `text`) a file in the connection's Jnana folder.
fn open_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    if args.get("file").is_some_and(|f| !f.is_null()) && str_arg(args, "path").is_none() {
        return adopt_file(client, args, t, cx);
    }
    // 17l: no path and no file: a new untitled query tab.
    if str_arg(args, "path").is_none_or(|p| p.trim().is_empty()) {
        return open_untitled(client, args, t, cx);
    }
    let name = str_arg(args, "path").ok_or_else(|| bad_args("path", "\"path\" is required: a file name in the connection's Jnana folder, like fixes/orders.sql"))?.to_string();
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let terminal = cx.update(|cx| own_terminal(client, args, cx))?;
    let connection: Uuid = cx.update(|cx| terminal.read(cx).connection());
    // 14i: before anything is created there.
    cx.update(|cx| super::check_hold(client, connection, cx))?;
    let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
    let path = file_in(&folder, &name)?;
    let created = !path.exists();
    let engine = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine));
    let mut answers = Vec::new();
    let mut jnana_named: Vec<String> = Vec::new();
    if created {
        let given = args.get("text").and_then(Value::as_str).unwrap_or("");
        // Phase 12: the new file's queries carry the agent's names; 14c:
        // Jnana's for those it left out.
        let mut records: Vec<(String, String, super::names::NamedBy)> = Vec::new();
        let named = match engine {
            Some(engine) if !given.trim().is_empty() => {
                let filled = super::names::fill(args, given, engine)?;
                jnana_named = jnana_names(&filled);
                let names = super::names::only_names(&filled);
                let (named, report) = super::names::write_into(given, &names, engine);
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
    }
    cx.update(|cx| super::claim_file(client, &file, cx))?;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (title, strip) = if created {
        (format!("Created {file_name}"), "created this file. You can type in it too; its edits are undone with ⌘Z.")
    } else {
        (format!("Opened {file_name}"), "is working in this file with you. Its edits are undone with ⌘Z.")
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, strip, AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    // The file reads in a moment; its text is in the tab once loaded.
    let mut out = cx.update(|cx| file_json_named(client, &file, engine, cx));
    out["step"] = json!(step);
    out["created"] = json!(created);
    if !answers.is_empty() {
        out["names"] = names_json(&answers, &jnana_named);
        let listed: Vec<(String, String)> = engine.map(|e| super::names::listed(&cx.update(|cx| file.read(cx).sql(cx)), e, None)).unwrap_or_default();
        set_queries(&file, ix, listed, cx);
    }
    Ok(out)
}

/// Tabs the user (or Jnana) opened that an agent works in: list_tabs keeps
/// saying who opened them.
#[derive(Default)]
struct UserOpened(std::collections::HashSet<gpui_kit::EntityId>);
impl gpui_kit::Global for UserOpened {}

fn note_user_opened(id: gpui_kit::EntityId, cx: &mut gpui_kit::App) {
    cx.default_global::<UserOpened>().0.insert(id);
}

/// Whether tab `id` was opened by the user (or Jnana), not by an agent.
pub(super) fn opened_by_user(id: gpui_kit::EntityId, cx: &gpui_kit::App) -> bool {
    cx.try_global::<UserOpened>().is_some_and(|u| u.0.contains(&id))
}

/// An open tab (a file, a scratch or a table tab) on a connection in agent
/// mode becomes one the agent works in: in front, with its strip.
fn adopt_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = readable_file(client, args, t, cx)?;
    show(&file, t, cx)?;
    // Opened by the user (or Jnana's scratch): it stays theirs in list_tabs.
    cx.update(|cx| note_user_opened(file.entity_id(), cx));
    cx.update(|cx| super::claim_file(client, &file, cx))?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&file, cx));
    let (step, ix) = begin_step(client, &file, &format!("Opened {name}"), &reason, "is working in this tab with you. Its edits are undone with ⌘Z.", AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    let mut out = cx.update(|cx| file_json(client, &file, cx));
    out["step"] = json!(step);
    Ok(out)
}

fn read_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = readable_file(client, args, t, cx)?;
    let mine = cx.update(|cx| Hub::global(cx).read(cx).files(client).contains(&file));
    let engine = engine_of(&file, cx);
    let mut out = cx.update(|cx| file_json_named(client, &file, engine, cx));
    out["yours"] = json!(mine);
    let version = out["version"].as_str().unwrap_or_default().to_string();
    // Changed since the version the agent names, else since its last read
    // or edit of this file.
    let since = str_arg(args, "since_version").map(str::to_string).or_else(|| cx.update(|cx| seen_version(&file, cx)));
    out["changed_since"] = json!(since.map(|s| s != version));
    // The user is typing: the editor has focus and the text moved since the
    // agent last saw it.
    let focused = cx
        .update_window(t.window, |_, window, cx| {
            use gpui_kit::Focusable as _;
            file.read(cx).editor().focus_handle(cx).is_focused(window)
        })
        .unwrap_or(false);
    out["user_typing"] = json!(focused && out["changed_since"] == json!(true));
    cx.update(|cx| saw_version(&file, version, cx));
    Ok(out)
}

/// `explain` and `export` with `file` + `statement`: that statement of the
/// file (1-based), and its session's open transaction, if one is (its rows
/// aren't seen from the agent's terminal until it commits). `None` without
/// `file`.
pub(super) fn file_statement(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Option<FileStatement>, AgentError> {
    if args.get("file").is_none_or(Value::is_null) {
        return Ok(None);
    }
    let file = readable_file(client, args, t, cx)?;
    let n = args.get("statement").and_then(Value::as_u64).ok_or_else(|| bad_args("statement", "with file, \"statement\" (1-based) says which of its statements"))? as usize;
    let engine = engine_of(&file, cx).ok_or_else(file_connection_gone)?;
    let (text, txn) = cx.update(|cx| {
        let f = file.read(cx);
        let txn = f.connection(cx).and_then(|c| super::tools::transaction_of(f.session_key(cx), c, cx));
        (f.sql(cx), txn)
    });
    let all = jnana_db::sql::split_statements(&text, engine);
    let sql = all.get(n.wrapping_sub(1)).cloned().ok_or_else(|| bad_args("statement", format!("the file has {} statements; \"statement\" is 1-based", all.len())))?;
    Ok(Some(FileStatement { name: name_in_file(&text, n - 1, engine), sql, txn: txn.filter(|t| t["open"] == json!(true)) }))
}

/// A statement of a file tab, for explain and export.
pub(super) struct FileStatement {
    pub sql: String,
    /// Its name in the file (the `-- jnana:` line above it), if it has one.
    pub name: Option<String>,
    /// The file session's open transaction, if one is.
    pub txn: Option<Value>,
}

/// edit_file's refusal when the text changed since `expected`.
fn version_refusal(expected: &str, now: &str) -> Option<AgentError> {
    (expected != now).then(|| {
        bad_args("expect_version", format!("the file changed since version {expected} (it is {now} now): the user may have typed, so your line numbers may be off"))
            .hint("read_file again, then edit with its version")
    })
}

/// The text version each file had when an agent last read or edited it.
#[derive(Default)]
struct SeenVersions(std::collections::HashMap<gpui_kit::EntityId, String>);
impl gpui_kit::Global for SeenVersions {}

fn seen_version(file: &Entity<QueryTab>, cx: &gpui_kit::App) -> Option<String> {
    cx.try_global::<SeenVersions>()?.0.get(&file.entity_id()).cloned()
}

fn saw_version(file: &Entity<QueryTab>, version: String, cx: &mut gpui_kit::App) {
    cx.default_global::<SeenVersions>().0.insert(file.entity_id(), version);
}

/// A file text's version: short and stable for the same text (read_file's
/// `version`, edit_file's `expect_version`).
pub(super) fn text_version(text: &str) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// `edit_file`'s lines and text: `start_line` (1-based), `end_line`
/// (default `start_line`) and `text`.
fn edit_args(args: &Value) -> Result<(usize, usize, String), AgentError> {
    let start = args.get("start_line").and_then(Value::as_u64).ok_or_else(|| bad_args("start_line", "\"start_line\" is required (1-based)"))? as usize;
    let end = args.get("end_line").and_then(Value::as_u64).map_or(start, |e| e as usize);
    let text = args.get("text").and_then(Value::as_str).ok_or_else(|| bad_args("text", "\"text\" is required: the new lines (empty deletes them)"))?.to_string();
    Ok((start, end, text))
}

/// Replaces lines `start_line..=end_line` with `text` (insert: end_line =
/// start_line - 1).
async fn edit_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    let (start, end, text) = edit_args(args)?;
    // expect_version: the version the agent's line numbers come from.
    if let Some(expected) = str_arg(args, "expect_version") {
        let now = cx.update(|cx| text_version(&file.read(cx).sql(cx)));
        if let Some(e) = version_refusal(expected, &now) {
            return Err(e);
        }
    }
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    // Phase 12: one name per statement in the new lines; 14c: Jnana's for
    // those the agent left out.
    let engine = engine_of(&file, cx);
    let filled = match engine {
        Some(engine) => super::names::fill(args, &text, engine)?,
        None => Vec::new(),
    };
    let jnana_named = jnana_names(&filled);
    let names = super::names::only_names(&filled);
    // Shown as "by X" / "Named by X": the registered name (QA).
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
    // The `-- jnana:` lines go into the edit itself (one ⌘Z undoes both)
    // where nothing sits above a statement; the tab then records them.
    let before = cx.update(|cx| file.read(cx).sql(cx));
    let prefix = line_offset(&before, start);
    // New SQL never runs into a statement above that has no terminator
    // (it would become part of it): the agent ends that one first.
    if let Some(engine) = engine
        && let Some(line) = unterminated_above(&before, prefix, engine)
        && !text.trim().is_empty()
        && !text.trim_start().starts_with(';')
    {
        return Err(err(Code::BadArgs, format!("the statement above (ending on line {line}) has no terminator, so your text would run into it")).hint(format!(
            "add {} at the end of line {line} first (edit_file that line), or put your text before that statement",
            if engine == jnana_db::Engine::Oracle { "; (or a / line after a PL/SQL block)" } else { ";" }
        )));
    }
    let asked = text.clone();
    // The lines the edit replaces, as they were (17l: Agent activity shows
    // them struck through under the entry; the agent sees what it replaced).
    let replaced: Vec<String> = if end >= start { before.lines().skip(start.saturating_sub(1)).take(end + 1 - start).map(str::to_string).collect() } else { Vec::new() };
    // Inserted after a last line that has no line break: it starts a line
    // of its own, never joined onto that line.
    let text = if end < start && !text.is_empty() && prefix >= before.len() && !before.is_empty() && !before.ends_with('\n') { format!("\n{text}") } else { text };
    let rest_at = line_offset(&before, end.max(start.saturating_sub(1)) + 1);
    // The file's bytes after the edited lines, which the edit keeps.
    let tail_len = before.len() - rest_at.min(before.len());
    let text = match engine {
        Some(engine) => with_names(&before, prefix, rest_at, &text, &names, engine),
        None => text,
    };
    show(&file, t, cx)?;
    let name = cx.update(|cx| name_of(&file, cx));
    let what = if end < start { format!("Inserted at line {start} of {name}") } else if start == end { format!("Edited line {start} of {name}") } else { format!("Edited lines {start}–{end} of {name}") };
    let (step, ix) = begin_step(client, &file, &what, &reason, "is editing this file with you. ⌘Z undoes its edit.", AgentState::Working("Editing a file".into()), cx)?;
    // The lines come into view, selected, before they change.
    cx.update_window(t.window, |_, window, cx| file.update(cx, |f, cx| f.reveal_lines(start, end.max(start), window, cx))).map_err(window_gone)?;
    sleep(cx, LOOK).await;
    let edit = cx
        .update_window(t.window, |_, window, cx| file.update(cx, |f, cx| f.replace_lines(start, end, &text, window, cx)))
        .map_err(window_gone)?;
    let edit = match edit {
        Ok(e) => e,
        Err(e) => {
            finish(&file, ix, Some("failed".into()), cx);
            return Err(bad_args("start_line", e));
        }
    };
    // Each new statement's name: written, or the user's / another comment kept.
    let mut answers = Vec::new();
    // Where the edited lines start in the file now (a line break added
    // for an insert at the end comes first).
    let lead = usize::from(text.starts_with('\n') && !asked.starts_with('\n'));
    if let Some(engine) = engine
        && !names.is_empty()
    {
        let after = cx.update(|cx| file.read(cx).sql(cx));
        let span = prefix..prefix + text.len();
        // A name line above the edited lines (outside them) is kept: only
        // statements with nothing above them, or a name inside the edit,
        // are named.
        let kept_above = |s: usize| matches!(jnana_db::names::above(&after, s, engine), (jnana_db::names::Above::Jnana(_) | jnana_db::names::Above::OtherComment, Some(r)) if r.start < prefix + lead);
        let starts: Vec<(usize, String)> = super::names::nameable(&after, engine)
            .into_iter()
            .filter(|r| span.contains(&r.start))
            .map(|r| r.start)
            .zip(names.iter().cloned())
            .filter(|(s, _)| starts_line(&after, *s) && !kept_above(*s))
            .collect();
        answers = name_statements(&file, &starts, &agent, &jnana_named, t, cx)?;
        let now = cx.update(|cx| file.read(cx).sql(cx));
        let touched: Vec<usize> = super::names::file_queries(&now, engine)
            .iter()
            .filter(|q| {
                let line = q["line"].as_u64().unwrap_or(0) as usize;
                line >= start && line < start + text.lines().count().max(1)
            })
            .filter_map(|q| q["statement"].as_u64().map(|n| n as usize))
            .collect();
        set_queries(&file, ix, super::names::listed(&now, engine, Some(&touched)), cx);
    }
    finish(&file, ix, Some(format!("−{} +{}", edit.removed, edit.added)), cx);
    calm_strip(client, &file, step, cx);
    let mut out = cx.update(|cx| file_json_named(client, &file, engine, cx));
    out["step"] = json!(step);
    out["removed"] = json!(edit.removed);
    out["added"] = json!(edit.added);
    if !answers.is_empty() {
        out["naming"] = names_json(&answers, &jnana_named);
    }
    // What is in the file now, read back: the lines written (with the
    // name lines Jnana added) and each new statement's name there.
    let now = cx.update(|cx| file.read(cx).sql(cx));
    // Counted from line `start` in the file now: a name changed above it
    // shifts its bytes, never what is read back.
    let prefix = line_offset(&now, start).min(now.len());
    let end_at = now.len().saturating_sub(tail_len).max(prefix);
    let written = now.get(prefix..end_at).unwrap_or_default().to_string();
    out["written"] = json!(written);
    out["start_line"] = json!(start);
    out["replaced"] = json!(replaced.join("\n"));
    // Counted from what is there: the agent's lines, and Jnana's name lines
    // apart.
    fn jnana_lines(s: &str) -> usize {
        s.lines().filter(|l| l.trim_start().starts_with("-- jnana:")).count()
    }
    let name_lines = jnana_lines(written.as_str()).saturating_sub(jnana_lines(asked.as_str()));
    out["added"] = json!(written.lines().count());
    out["name_lines_added"] = json!(name_lines);
    if written.trim_end() != asked.trim_end() {
        out["written_note"] = json!("What the file has now differs from your text: Jnana adds a name line (-- jnana: …) above each new statement. written is exactly what is there.");
    }
    if let Some(engine) = engine {
        let span = prefix.min(end_at)..end_at.max(prefix + 1);
        let found = names_in(&now, span.clone(), engine);
        // The report is read back from the file: never a name that isn't
        // there, and never another's for the agent's own.
        if !answers.is_empty() || !names.is_empty() {
            out["naming"] = naming_from_file(&now, span, &names, &jnana_named, engine);
        }
        out["names"] = json!(found);
    }
    // A name sent for a statement that takes none (COMMIT, a client
    // command) is said, never dropped silently (live Oracle retest).
    let dropped: Vec<String> = super::names::sent(args).into_iter().filter(|n| !n.is_empty() && !names.contains(n)).collect();
    if !dropped.is_empty() {
        out["names_not_written"] = json!(dropped
            .iter()
            .map(|n| json!({ "name": n, "why": "No statement here takes it: COMMIT, ROLLBACK and client commands take no name, so Jnana wrote no -- jnana: line for it." }))
            .collect::<Vec<_>>());
    }
    // The version after the edit is what the agent knows now.
    let version = text_version(&now);
    out["version"] = json!(version);
    cx.update(|cx| saw_version(&file, version, cx));
    Ok(out)
}

/// What happened to each name sent for the statements starting in `span`
/// of the file's `text` now, read from the file: `written` (the name sent
/// is above it; `named_by` agent, or jnana for one Jnana made), `kept the
/// name already there` (another `-- jnana:` name was above it before),
/// `kept the existing comment`, or `not named` (a command takes none).
fn naming_from_file(text: &str, span: std::ops::Range<usize>, sent: &[String], jnana: &[String], engine: jnana_db::Engine) -> Value {
    let stmts: Vec<_> = jnana_db::sql::split_with_ranges(text, engine).into_iter().filter(|r| span.contains(&r.start)).collect();
    // Names pair with the statements that take one (commands take none).
    let mut next = 0;
    json!(stmts
        .iter()
        .map(|r| {
            let stmt = text.get(r.clone()).unwrap_or_default();
            let command = jnana_terminal::names::is_command(stmt);
            let asked = if command {
                None
            } else {
                next += 1;
                sent.get(next - 1).filter(|s| !s.is_empty())
            };
            let line = text[..r.start].matches('\n').count() + 1;
            match jnana_db::names::above(text, r.start, engine).0 {
                jnana_db::names::Above::Jnana(n) if asked == Some(&n) => {
                    json!({ "line": line, "name": n, "result": "written", "named_by": if jnana.contains(&n) { "jnana" } else { "agent" } })
                }
                jnana_db::names::Above::Jnana(n) => json!({ "line": line, "name": n, "result": "kept the name already there", "sent": asked }),
                jnana_db::names::Above::OtherComment => json!({ "line": line, "name": null, "result": "kept the existing comment", "sent": asked }),
                jnana_db::names::Above::Nothing if command => {
                    json!({ "line": line, "name": null, "result": "not named (a command)", "sent": asked })
                }
                jnana_db::names::Above::Nothing => json!({ "line": line, "name": null, "result": "not named", "sent": asked }),
            }
        })
        .collect::<Vec<_>>())
}

/// The line a statement wholly above byte `prefix` of `text` ends on, when
/// nothing terminates it before `prefix` (no `;`, nor Oracle's `/` line):
/// SQL inserted there would run into it. `None` when it is terminated,
/// when there is none, or when `prefix` is inside a statement (an edit
/// within it).
fn unterminated_above(text: &str, prefix: usize, engine: jnana_db::Engine) -> Option<usize> {
    let prefix = prefix.min(text.len());
    let last = jnana_db::sql::split_with_ranges(text, engine).into_iter().filter(|r| r.start < prefix).last()?;
    if last.end > prefix {
        return None;
    }
    let between = &text[last.end..prefix];
    let ended = between.trim_start().starts_with(';') || (engine == jnana_db::Engine::Oracle && between.lines().any(|l| l.trim() == "/"));
    (!ended).then(|| text[..last.end].matches('\n').count() + 1)
}

/// `naming` (what happened to each name sent) as the file has it: a name
/// found above a new statement reads "written", whatever the tab said
/// (it may call a statement it doesn't know, like `SELEC 1`, a command).
#[cfg_attr(not(test), allow(dead_code))]
fn reconcile_naming(naming: &mut [Value], found: &[Value]) {
    for n in naming.iter_mut() {
        let there = found.iter().any(|f| f["name"] == n["name"]);
        if there && n["result"] == json!("not named (a command)") {
            n["result"] = json!("written");
        }
    }
}

/// The statements of `text` that start in `span` (the edit's bytes), each
/// with the name written above it in the file (null: none): what the edit
/// left there, read back.
fn names_in(text: &str, span: std::ops::Range<usize>, engine: jnana_db::Engine) -> Vec<Value> {
    jnana_db::sql::split_with_ranges(text, engine)
        .into_iter()
        .filter(|r| span.contains(&r.start))
        .map(|r| {
            let name = match jnana_db::names::above(text, r.start, engine).0 {
                jnana_db::names::Above::Jnana(n) => Some(n),
                _ => None,
            };
            json!({ "line": text[..r.start].matches('\n').count() + 1, "name": name })
        })
        .collect()
}

/// `text` (replacing bytes `prefix..rest` of the file's `before`) with a
/// `-- jnana:` line above each of its nameable statements that has nothing
/// above it in the file as it will be. A name above the edited lines (the
/// user's, say) is left to the tab, which keeps a user's name.
fn with_names(before: &str, prefix: usize, rest: usize, text: &str, names: &[String], engine: jnana_db::Engine) -> String {
    let (prefix, rest) = (prefix.min(before.len()), rest.clamp(prefix.min(before.len()), before.len()));
    let tail = &before[rest..];
    let joined = if text.is_empty() || text.ends_with('\n') || tail.is_empty() { format!("{}{text}{tail}", &before[..prefix]) } else { format!("{}{text}\n{tail}", &before[..prefix]) };
    // A statement that shares a line with the one before (`SELECT 1;
    // SELECT 2;`) gets no name line: that would split the agent's line.
    let stmts: Vec<_> = super::names::nameable(&joined, engine).into_iter().filter(|r| r.start >= prefix && r.start < prefix + text.len()).collect();
    let mut edits = Vec::new();
    for (r, name) in stmts.iter().zip(names).filter(|(r, _)| starts_line(&joined, r.start)) {
        if let (jnana_db::names::Above::Nothing, _) = jnana_db::names::above(&joined, r.start, engine)
            && let Some((range, insert)) = jnana_db::names::edit(&joined, r.start, &jnana_db::names::Decision::Add(name.clone()), engine)
            && range.start >= prefix
            && range.end <= prefix + text.len()
        {
            edits.push((range.start - prefix..range.end - prefix, insert));
        }
    }
    let mut out = text.to_string();
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (r, s) in edits {
        if out.is_char_boundary(r.start) && out.is_char_boundary(r.end) {
            out.replace_range(r, &s);
        }
    }
    out
}

/// Whether byte `at` of `text` begins its line (only spaces before it).
fn starts_line(text: &str, at: usize) -> bool {
    text.get(..at).is_some_and(|before| before.rsplit('\n').next().is_none_or(|l| l.trim().is_empty()))
}

fn save_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    show(&file, t, cx)?;
    let name = cx.update(|cx| name_of(&file, cx));
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let (step, ix) = begin_step(client, &file, &format!("Saved {name}"), &reason, "is working in this file with you. Its edits are undone with ⌘Z.", AgentState::Idle, cx)?;
    let outcome = cx.update(|cx| file.update(cx, |f, cx| f.save_now(cx)));
    let (saved, error) = match outcome {
        SaveOutcome::Saved | SaveOutcome::NothingToSave => (true, None),
        SaveOutcome::NeedsLocation => (false, Some("the tab has no file yet; the user saves it with ⌘S".to_string())),
        SaveOutcome::Failed(e) => (false, Some(e)),
    };
    finish(&file, ix, Some(if saved { "saved".into() } else { "not saved".into() }), cx);
    let (path, scratch) = cx.update(|cx| {
        let f = file.read(cx);
        (f.file_path().map(|p| p.display().to_string()), f.is_scratch())
    });
    Ok(save_answer(step, saved, error, path, scratch))
}

/// Why a file's writes go without a dry run, on the approval card.
pub(super) const FILE_NO_DRY_RUN: &str = "files can't be dry-run yet";

/// The writes of a file run wait for the user's Run it on the approval
/// card in the agent's terminal on the file's connection (no dry run:
/// [`FILE_NO_DRY_RUN`]): approved, no card shown, or stopped with the
/// answer (declined, no answer, cancelled; nothing ran).
#[allow(clippy::too_many_arguments)]
async fn approve_file_writes(
    client: ClientId,
    file: &Entity<QueryTab>,
    writes: &[&str],
    engine: jnana_db::Engine,
    reason: &str,
    args: &Value,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<FileApproval, AgentError> {
    let connection = cx.update(|cx| file.read(cx).connection(cx)).ok_or_else(file_connection_gone)?;
    let terminal = cx.update(|cx| Hub::global(cx).read(cx).session_terminals_on(client, connection, cx).into_iter().next());
    let Some(terminal) = terminal else {
        return Err(err(Code::NeedsUser, "this file writes, and a write from a file waits for the user's Run it on the approval card in your terminal on this connection; you have none open")
            .hint("open_terminal on this connection, then call run_file again (or run the writes there with run)"));
    };
    let sql = writes.iter().map(|w| terminated_for(w, engine)).collect::<Vec<_>>().join("\n");
    let mut a = args.clone();
    a["_no_dry_run"] = json!(FILE_NO_DRY_RUN);
    // The card answers the writes alone: Jnana's own questions never apply
    // to an agent's statement, so the file tab asks none.
    Ok(match super::approval::approve(client, &a, &terminal, &sql, reason, t, cx).await? {
        super::approval::Approval::Stopped(reply) => FileApproval::Stopped(reply),
        super::approval::Approval::Approved { kind, always_since, .. } => FileApproval::Approved { kind, always_since },
        super::approval::Approval::NotNeeded => FileApproval::NoCard,
        // The user's Always allow for this kind: no card.
        super::approval::Approval::AlwaysAllowed { kind, since, .. } => FileApproval::AlwaysAllowed { kind, since },
    })
}

/// Where MySQL's / MariaDB's "near '…' at line N" points in `sql` (bytes
/// before it): the quoted text found in the statement (live MariaDB
/// retest: the position said the database didn't say where).
pub(super) fn near_offset(message: &str, sql: &str) -> Option<usize> {
    let start = message.find("near '")? + "near '".len();
    let rest = &message[start..];
    let end = rest.rfind("' at line").unwrap_or(rest.len());
    let snippet = &rest[..end];
    if snippet.is_empty() {
        return None;
    }
    sql.find(snippet).or_else(|| sql.find(snippet.lines().next()?.trim_end()))
}

/// Whether autosave's write is pending for `tab` (`save_state` Pending).
pub(super) fn saving(tab: &QueryTab, cx: &gpui_kit::App) -> bool {
    tab.save_state(cx) == Some(jnana_query::SaveState::Pending)
}

/// One statement of a file as answers list it: its number (1-based), its
/// SQL and its kind of write (null for a read or one with no kind).
fn statement_json(n: usize, sql: &str, engine: jnana_db::Engine) -> Value {
    json!({
        "statement": n,
        "sql": sql.trim(),
        "kind": jnana_db::AllowKind::of_script(sql, engine).map(jnana_db::AllowKind::word),
    })
}

/// run_file's answer when its card ended without running anything (Don't
/// run, no answer, cancelled): a step of its own in Activity, every
/// chosen statement listed as not run (one entry each), and which ones the
/// card covered (live Oracle retest: step null, one joined string, the
/// count missing).
fn file_stopped(client: ClientId, args: &Value, file: &Entity<QueryTab>, mut reply: Value, covered: &[Value], chosen: Vec<Value>, reason: &str, cx: &mut AsyncApp) -> Value {
    let name = cx.update(|cx| name_of(file, cx));
    let status = reply["status"].as_str().unwrap_or("stopped").to_string();
    let outcome = match status.as_str() {
        "declined" => "not run: the user chose Deny",
        "no_answer" => "not run: no answer",
        _ => "not run",
    };
    if let Ok((step, ix)) = begin_step(client, file, &format!("Asked to run {name}"), reason, "asked the user on the approval card.", AgentState::Idle, cx) {
        super::record::claim_file(args, file, ix, cx);
        finish(file, ix, Some(outcome.into()), cx);
        reply["step"] = json!(step);
    }
    let numbers: Vec<String> = covered.iter().filter_map(|c| c["statement"].as_u64()).map(|n| n.to_string()).collect();
    let card = match numbers.len() {
        0 => String::new(),
        1 => format!("The card covered statement {}. ", numbers[0]),
        _ => format!("One card covered statements {} together. ", numbers.join(", ")),
    };
    if status == "declined" {
        reply["message"] = json!(format!(
            "{card}The user chose Deny, so none of the {} statement{} you asked for ran (see not_run). Nothing was written.",
            chosen.len(),
            if chosen.len() == 1 { "" } else { "s" }
        ));
    }
    reply["card_covered"] = json!(covered);
    reply["not_run"] = json!(chosen);
    reply["file"] = json!(file.entity_id().as_u64());
    reply
}

/// How a file's writes were approved before the run.
enum FileApproval {
    /// The user's Allow on the card. `kind`: the writes' kind;
    /// `always_since`: the card's Always allow, chosen.
    Approved { kind: Option<jnana_db::AllowKind>, always_since: Option<String> },
    /// No card was shown (nothing to ask about).
    NoCard,
    /// No card: the user always allows this kind of write here.
    AlwaysAllowed { kind: jnana_db::AllowKind, since: String },
    /// Declined or not answered: the agent's reply, nothing ran.
    Stopped(Value),
}

/// A statement as the approval card shows it: ended (`;`, or a PL/SQL
/// block's `/` line on Oracle).
fn terminated_for(stmt: &str, engine: jnana_db::Engine) -> String {
    let s = stmt.trim_end();
    if engine == jnana_db::Engine::Oracle && super::check_tools::procedural_kind(s, engine).is_some() {
        format!("{s}\n/")
    } else {
        super::object_tools::terminated(s)
    }
}

/// `release_file { file }`: the file tab is the user's again.
fn release_file(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
    if args.get("file").is_none_or(Value::is_null) {
        return Err(bad_args("file", "\"file\" is required: the id, handle (f1), path or title of a file tab of yours (see list_tabs)"));
    }
    let file = own_file(client, args, cx)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let title = cx.update(|cx| name_of(&file, cx));
    if cx.update(|cx| file.read(cx).is_running()) {
        return Err(busy("the file is running; wait for it (or stop it) before releasing it"));
    }
    // QA Run 23 (phase 23, defect 3): letting go of the user's file is a
    // step like the others, never silent: a numbered row in Activity (the
    // tab's and the connection's), and the strip says so in words, as a
    // terminal logs "{name} left". A tab whose connection is gone has no
    // Activity to log in; it is released all the same.
    let step = begin_step(client, &file, &format!("Released {title}"), &reason, "is releasing this file.", AgentState::Idle, cx).ok();
    if let Some((_, ix)) = step {
        finish(&file, ix, Some("released".into()), cx);
    }
    let shown = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).unwrap_or_default();
    let at = chrono::Local::now().format("%H:%M").to_string();
    cx.update(|cx| {
        Hub::global(cx).update(cx, |h, cx| h.release_file(client, &file, cx));
        file.update(cx, |f, cx| f.set_released(Some((&shown, &at)), cx));
    });
    let mut out = json!({ "released": title, "file": file.entity_id().as_u64(), "opened_by": "the user", "edits_kept": true });
    if let Some((n, _)) = step {
        out["step"] = json!(n);
    }
    Ok(out)
}

/// `save_file`'s answer: saved or why not, and where; a scratch says it
/// saves itself (its file is Jnana's, not one the user picked).
fn save_answer(step: u32, saved: bool, error: Option<String>, path: Option<String>, scratch: bool) -> Value {
    let mut out = json!({ "step": step, "saved": saved, "error": error, "path": path });
    if scratch {
        out["scratch"] = json!(true);
        out["note"] = json!("This is the connection's scratch: it saves itself as you and the user type; there is nothing to save.");
    }
    out
}

/// Runs the file (or statement `statement`, 1-based) in its tab, like
/// ⌘⇧↵; not on a read-only connection.
async fn run_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    let reason = str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: one sentence the user reads in Activity"))?.to_string();
    // The connection waits for the macOS keychain: nothing can run, so no
    // card is shown and the answer says so at once, as run does (live
    // MariaDB retest: a card waited 10 minutes and never said why).
    let keychain = cx.update(|cx| {
        let connection = file.read(cx).connection(cx)?;
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        registry.waits_for_keychain(connection).then(|| registry.profile(connection).map(|p| p.display_name()).unwrap_or_default())
    });
    if let Some(name) = keychain {
        return Err(super::tools::keychain_wait_on(&name));
    }
    // Stuck fix: a lost or connecting connection answers at once, the
    // file's statements as not run.
    if let Some(answer) = cx.update(|cx| {
        let connection = file.read(cx).connection(cx)?;
        let text = file.read(cx).sql(cx);
        super::tools::connection_not_connected(connection, json!([{ "sql": text, "why": "not connected: nothing was sent" }]), cx)
    }) {
        return Ok(answer);
    }
    let access = cx.update(|cx| {
        let connection = file.read(cx).connection(cx)?;
        let profile = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?.clone();
        Some((super::access::access_of(&profile), profile.engine))
    });
    let statement = args.get("statement").and_then(Value::as_u64).map(|n| n as usize);
    // The file session's open transaction before the run, for what a
    // ROLLBACK in it undid (explore-pg trace: it said "0 rows changed").
    let open_before = cx.update(|cx| {
        let key = file.read(cx).session_key(cx)?;
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        registry.txn(key).map(|t| ((!t.uncounted()).then(|| t.writes.len()), t.rows_changed))
    });
    // The user's Always allow for these writes, said in the answer.
    let mut always_allowed: Option<(jnana_db::AllowKind, String)> = None;
    // Approved on the card: the writes' kind and the card's Always allow.
    let mut on_card: Option<(Option<jnana_db::AllowKind>, Option<String>)> = None;
    // The statements the card covered.
    let covered: Vec<Value>;
    match access {
        // Reads run as they are. A write never runs unchecked: files can't
        // be dry-run yet, so like procedural code it waits for the user's
        // Run it on the approval card in the agent's terminal there.
        Some((AgentAccess::AskWrites, engine)) => {
            let text = cx.update(|cx| file.read(cx).sql(cx));
            let all = jnana_db::sql::split_statements(&text, engine);
            let chosen: Vec<&String> = match statement {
                Some(n) => all.get(n.saturating_sub(1)).into_iter().collect(),
                None => all.iter().collect(),
            };
            // Each chosen statement with its number (1-based) in the file.
            let numbered: Vec<(usize, &String)> = match statement {
                Some(n) => all.get(n.saturating_sub(1)).map(|s| (n, s)).into_iter().collect(),
                None => all.iter().enumerate().map(|(i, s)| (i + 1, s)).collect(),
            };
            // A statement no server can parse (`SELEC 1`) is no write to
            // ask about: the server's error comes back (live MariaDB retest).
            // Nor is ROLLBACK / COMMIT (transaction control; COMMIT still
            // waits under Confirm commits, by the tab's rules).
            let asks = |s: &str| !jnana_db::gate::is_plain_read(s, engine) && !super::approval::unparsable(s, engine) && !super::approval::transaction_control(s, engine);
            // Jnana's own questions (no WHERE, TRUNCATE, one that commits by
            // itself) never apply to an agent's statement: the one card
            // covers every write chosen, and the file runs to its end.
            let writes: Vec<&str> = chosen.iter().filter(|s| asks(s)).map(|s| s.as_str()).collect();
            // The statements the one card covers (the writes together).
            covered = numbered.iter().filter(|(_, s)| asks(s)).map(|(n, s)| statement_json(*n, s, engine)).collect();
            if !writes.is_empty() {
                let reason = str_arg(args, "reason").unwrap_or("").to_string();
                match approve_file_writes(client, &file, &writes, engine, &reason, args, t, cx).await? {
                    FileApproval::Stopped(reply) => {
                        // Every statement, each with why it didn't run.
                        let all_chosen: Vec<Value> = numbered
                            .iter()
                            .map(|(n, s)| {
                                let mut v = statement_json(*n, s, engine);
                                v["why"] = json!(if asks(s) { "on the card the user answered" } else { "the card comes before anything in the file runs" });
                                v
                            })
                            .collect();
                        return Ok(file_stopped(client, args, &file, reply, &covered, all_chosen, &reason, cx));
                    }
                    FileApproval::Approved { kind, always_since, .. } => {
                        on_card = Some((kind, always_since));
                    }
                    FileApproval::AlwaysAllowed { kind, since } => always_allowed = Some((kind, since)),
                    FileApproval::NoCard => {}
                }
            }
        }
        _ => {
            return Err(err(
                Code::ReadOnly,
                "this connection is read only, so a file's writes can't run here. Run its reads in your terminal with run, or hand a write to the user with ask_to_run.",
            ));
        }
    }
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(RUN_WAIT.as_millis() as u64));
    let (running, count, name, before) = cx.update(|cx| {
        let f = file.read(cx);
        (f.is_running(), f.statement_count(), name_of(&file, cx), f.messages().len())
    });
    if running {
        return Err(busy("the file is running; wait for it"));
    }
    if let Some(n) = statement
        && (n == 0 || n > count)
    {
        return Err(bad_args("statement", format!("the file has {count} statements; \"statement\" is 1-based")));
    }
    // Phase 12: one name per statement that runs (one already named in the
    // file needs none), written above it before the run.
    let engine = engine_of(&file, cx).ok_or_else(file_connection_gone)?;
    // Shown as "by X" / "Named by X": the registered name (QA).
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
    let text_now = cx.update(|cx| file.read(cx).sql(cx));
    let all = jnana_db::sql::split_with_ranges(&text_now, engine);
    let chosen: Vec<usize> = match statement {
        Some(n) => vec![n],
        None => (1..=all.len()).collect(),
    };
    let nameable: Vec<std::ops::Range<usize>> = chosen
        .iter()
        .filter_map(|n| all.get(n - 1).cloned())
        // The terminal's rule, as `names::nameable`: a statement Jnana
        // can't name still takes one; commands take none.
        .filter(|r| text_now.get(r.clone()).is_some_and(|s| !s.trim().is_empty() && !jnana_terminal::names::is_command(s)))
        .collect();
    let sent = super::names::sent(args);
    if !nameable.is_empty() && sent.len() > nameable.len() {
        let chosen_text: String = chosen.iter().filter_map(|n| all.get(n - 1)).filter_map(|r| text_now.get(r.clone())).collect::<Vec<_>>().join(";\n");
        return Err(super::names::extra(nameable.len(), sent.len(), &super::names::commands_in(&chosen_text, engine)));
    }
    // 14c: the names sent, in order; a statement with its own `-- jnana:`
    // name keeps it; the rest get Jnana's.
    let mut starts: Vec<(usize, String)> = Vec::new();
    let mut jnana_named: Vec<String> = Vec::new();
    for (i, r) in nameable.iter().enumerate() {
        let given = sent.get(i).filter(|s| !s.is_empty());
        match (given, jnana_db::names::above(&text_now, r.start, engine).0) {
            (Some(n), _) => starts.push((r.start, n.clone())),
            (None, jnana_db::names::Above::Jnana(_)) => {}
            (None, _) => {
                let taken: Vec<String> = starts.iter().map(|(_, n)| n.clone()).collect();
                let n = super::names::distinct(super::names::generated(text_now.get(r.clone()).unwrap_or_default(), engine, i), &taken);
                jnana_named.push(n.clone());
                starts.push((r.start, n));
            }
        }
    }
    let answers = name_statements(&file, &starts, &agent, &jnana_named, t, cx)?;
    // Phase 23 (QA Run 23, defect 4): the run reads who named each statement
    // from History, where those names are still queued: wait for them, or
    // one run is stored under three authors.
    names_landed(cx).await;
    show(&file, t, cx)?;
    let title = match statement {
        Some(n) => format!("Ran statement {n} of {name}"),
        None => format!("Ran {name}"),
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, "is running this file. Results show below, and what didn't run shows in the tab's Activity.", AgentState::Working("Running a file".into()), cx)?;
    super::record::claim_file(args, &file, ix, cx);
    let named_text = cx.update(|cx| file.read(cx).sql(cx));
    set_queries(&file, ix, super::names::listed(&named_text, engine, Some(&chosen)), cx);
    cx.update_window(t.window, |_, window, cx| {
        file.update(cx, |f, cx| match statement {
            Some(n) => f.reveal_statement(n, window, cx),
            None => {
                let lines = f.sql(cx).lines().count().max(1);
                f.reveal_lines(1, lines, window, cx)
            }
        })
    })
    .map_err(window_gone)?;
    sleep(cx, LOOK).await;
    let _ = before;
    // The user's rule: Jnana's own questions (no WHERE, TRUNCATE, one that
    // commits by itself) never apply to an agent's statement, files
    // included; the write card or Always allow writes decides. Each
    // statement the tab could ask about is sent already answered, alone;
    // the rest run in one go between them, and the file runs to its end.
    let named_text = cx.update(|cx| file.read(cx).sql(cx));
    let statements = jnana_db::sql::split_statements(&named_text, engine);
    let segments = plan_segments(statement, &statements, engine);
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    // Where Activity's log stood before this run: its step's last word is
    // read from what the run logged after it (settle_when_ended).
    let log_mark = cx.update(|cx| jnana_connections::StatementLog::try_global(cx).map_or(0, |l| l.read(cx).activity().last_seq()));
    let all = run_segments(&file, segments, &statements, request, &name, &reason, wait, t.window, cx).await?;
    let timed_out = all.timed_out;
    // The row says how many statements failed ("1 failed").
    let failed = all.ran.iter().filter(|r| r.body == "error").count() as u32;
    cx.update(|cx| {
        let Some(connection) = file.read(cx).connection(cx) else { return };
        AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.failed_statements = Some(failed), cx));
    });
    let out = cx.update(|cx| {
        let named_now = file.read(cx).sql(cx);
        run_file_answer(step, timed_out, &all.ran, all.shown_ix, all.result.clone(), all.error_text.as_deref(), all.messages.clone(), &named_now, engine)
    });
    let mut out = out;
    let ran_ix = |ix: usize| all.ran.iter().any(|r| r.statement == Some(ix) && r.body != "pending");
    if let Some((k, asked)) = all.dialog {
        // The tab asked after all (its state changed under the run): what
        // the user answered, said as it happened.
        let not_run: Vec<String> = if statement.is_some() { Vec::new() } else { statements.iter().enumerate().skip(k).filter(|(ix, _)| !ran_ix(*ix)).map(|(_, s)| s.clone()).collect() };
        file_confirm_outcome(&mut out, k, statements.get(k - 1).map_or("", String::as_str), Some(asked), ran_ix(k - 1), not_run);
    } else {
        // Never left out (live MariaDB retest: no confirmation at all).
        out["confirmation"] = json!({ "statement": null, "sql": null, "answer": "not_asked", "note": NOT_ASKED });
        // A failure or the wait ending stops the run between its parts:
        // what was never sent is listed, never left out.
        // Why the rest wasn't sent, as the tab's rows will say it.
        let notes = cx.update(|cx| file.read(cx).not_sent_notes());
        let unsent = unsent_json(&statements, &all, unsent_cause(&all, &notes));
        // Nothing ran and the tab says why (Couldn't connect, …): the agent
        // is told what the user reads, in the panel's own words, and that
        // nothing was sent (QA run 24: a connect failure answered with the
        // driver's line alone, and no not_run).
        if all.ran.is_empty() && all.error_text.is_some()
            && let Some(n) = notes.iter().find(|n| !n.not_run)
        {
            out["nothing_sent"] = json!(true);
            out["not_sent"] = json!({ "title": n.title, "sentence": n.sentence });
            out["message"] = json!(format!("{}. {}", n.title.trim_end_matches('.'), n.sentence));
        }
        if !unsent.is_empty() {
            out["not_run"] = json!(unsent);
        }
        // The user is told the same in the tab's Activity, also for the
        // parts run_file never sent, which the tab never ran (phase 23).
        cx.update(|cx| list_unsent_in_tab(&file, &statements, &all, cx));
    }
    // wait_ms ended inside a part: the part goes on, so the statements
    // after the slow one still run. Listed with the statements, never in
    // not_run, and said (QA run 24: the answer named neither, then they
    // ran).
    let queued = still_to_run(&statements, &all);
    if let (Some(first), Some(last)) = (queued.first(), queued.last()) {
        let (a, b) = (first["statement"].clone(), last["statement"].clone());
        if let Some(ss) = out["statements"].as_array_mut() {
            ss.extend(queued.iter().cloned());
        }
        out["part_continues"] = json!({
            "through": b,
            "message": if a == b {
                format!("Statement {a} is still to run: this part of the file continues after the running statement, so it runs without another call.")
            } else {
                format!("Statements {a} to {b} are still to run: this part of the file continues after the running statement, so they run without another call.")
            },
        });
    }
    // wait_ms ended while a part still waited for its connection: nothing
    // of it started, so it is neither running nor not run. Said as it is,
    // with each of its statements, and never "running".
    if let Some((first, last)) = all.connecting {
        connecting_answer(&mut out, &statements, &all, first, last);
    }
    out["naming"] = names_json(&answers, &jnana_named);
    // Confirm commits held the agent's COMMIT (never sent behind the
    // user's back): it and the statements after it are listed as not run.
    if let Some(h) = &all.held {
        let mut not_run: Vec<Value> = vec![json!({ "statement": h.statement + 1, "sql": h.sql, "why": "Confirm commits held this COMMIT for the user's Commit bar" })];
        not_run.extend(
            statements
                .iter()
                .enumerate()
                .skip(h.statement + 1)
                .take(h.rest)
                .map(|(ix, s)| json!({ "statement": ix + 1, "sql": s, "why": "after the held COMMIT: the file run stopped there" })),
        );
        if let Some(earlier) = out.get("not_run").and_then(Value::as_array) {
            for e in earlier {
                if !not_run.iter().any(|n| n["sql"] == e["sql"]) {
                    not_run.push(e.clone());
                }
            }
        }
        out["not_run"] = json!(not_run);
        out["commit"] = json!({
            "statement": h.statement + 1,
            "sql": h.sql,
            "held": true,
            "status": "waits_for_user",
            "message": "Confirm commits is on for this connection, so your COMMIT wasn't run (nor anything after it): its transaction waits for the user's Commit. Call wait_transaction with this file.",
            "next": "wait_transaction",
        });
    }
    if let Some((kind, since)) = &always_allowed {
        out["by"] = json!("always_allow");
        out["always_allowed"] = json!({
            "kind": kind.word(),
            "since": since,
            "message": format!("Its writes ran without the approval card: the user chose Always allow your {} on this connection ({}).", kind.word(), super::tools::since_word(since)),
            // What it covered, as a card would have (explore-pg trace).
            "covered": covered,
        });
        out["kind"] = json!(kind.word());
    }
    // Every kind the writes are, not null while card_covered has kinds
    // (explore-pg trace).
    let kinds: Vec<Value> = {
        let mut k: Vec<Value> = covered.iter().map(|c| c["kind"].clone()).filter(|k| !k.is_null()).collect();
        k.dedup();
        k
    };
    if !kinds.is_empty() {
        out["kinds"] = json!(kinds);
        // Said, not left out (explore-pg trace): files have no dry run.
        out["dry_run"] = json!({ "status": "not_possible", "why": "files can't be dry-run yet", "message": "Jnana didn't dry-run these writes: files can't be dry-run yet, so the user approved them on the card (or their Always allow covered them) instead." });
    }
    // Shown on the card and approved there (live Oracle retest: run_file
    // never said so), with the statements the one card covered.
    if let Some((kind, always_since)) = &on_card {
        out["by"] = json!("user_on_card");
        out["approved_on_card"] = json!(true);
        // The card's kind, else the first write's (never null while
        // card_covered names kinds).
        out["kind"] = kind.map(|k| json!(k.word())).or_else(|| covered.iter().map(|c| c["kind"].clone()).find(|k| !k.is_null())).unwrap_or(Value::Null);
        out["card_covered"] = json!(covered);
        if let (Some(kind), Some(since)) = (kind, always_since) {
            out["always_allow"] = json!({
                "on": true,
                "kind": kind.word(),
                "since": since,
                "message": format!("The user approved these on the card and chose Always allow your {} on this connection ({}): from now on they run without asking. They can revoke it at any time.", kind.word(), super::tools::since_word(since)),
            });
        }
    } else if always_allowed.is_none() && !covered.is_empty() {
        out["approved_on_card"] = json!(false);
    }
    let outcome = if all.connecting.is_some() {
        WAITING_OUTCOME.to_string()
    } else if timed_out {
        "still running".to_string()
    } else if out["status"] == json!("declined") {
        "cancelled at the confirmation".to_string()
    } else if out["status"] == json!("no_answer") {
        "waits for the user".to_string()
    } else if out["failed"].as_u64().unwrap_or(0) > 0 {
        "failed".to_string()
    } else {
        "done".to_string()
    };
    // Writes that wait for Commit in the file's session aren't saved yet.
    let mut out = out;
    if !timed_out {
        let txn = cx.update(|cx| {
            let key = file.read(cx).session_key(cx);
            if let Some(key) = key {
                super::wait_tools::note_file_session(file.entity_id(), key, cx);
            }
            let f = file.read(cx);
            super::tools::transaction_of(key, f.connection(cx)?, cx)
        });
        let id = file.entity_id().as_u64();
        out["transaction"] = file_transaction(txn, id);
        // Writes that ran and left nothing open: saved at once (autocommit).
        let wrote = out["statements"].as_array().is_some_and(|ss| {
            ss.iter().any(|s| s["status"] == "done" && s["sql"].as_str().is_some_and(|q| jnana_db::safety::is_write(q, engine)))
        });
        super::tools::say_autocommit(&mut out, wrote, engine);
        // A ROLLBACK that ran says what it undid, not its "0 rows".
        if let Some((writes, rows)) = open_before
            && let Some(ss) = out["statements"].as_array_mut()
        {
            for s in ss.iter_mut().filter(|s| s["status"] == "done" && s["sql"].as_str().is_some_and(|q| q.trim_start().to_ascii_uppercase().starts_with("ROLLBACK") && !q.to_ascii_uppercase().contains(" TO "))) {
                s["rolled_back"] = json!({ "writes": writes, "rows_changed": rows });
                s["note"] = json!(match writes {
                    Some(0) => "Rolled back the open transaction: it held no writes, so nothing was undone.".to_string(),
                    Some(n) => format!("Rolled back {n} write{} ({} changed): none of it is saved.", if n == 1 { "" } else { "s" }, jnana_terminal::write_report::rows_word(rows)),
                    None => "Rolled back the open transaction and the writes Jnana couldn't count in it: none of it is saved.".to_string(),
                });
            }
        }
    }
    finish(&file, ix, Some(outcome), cx);
    if timed_out {
        // The statement the step's last word waits on: the one running, or
        // the first of the part still waiting for its connection.
        let slow = match all.connecting {
            Some((first, _)) => statements.get(first - 1).cloned(),
            None => all.ran.iter().find(|r| r.body == "pending").and_then(|r| r.statement).and_then(|i| statements.get(i).cloned()),
        };
        settle_when_ended(&file, ix, log_mark, slow, cx);
    }
    calm_strip(client, &file, step, cx);
    Ok(out)
}

/// How the user answered the file tab's confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    /// Run anyway: the statement ran.
    Confirmed,
    /// Cancel (Esc): it didn't run.
    Declined,
    /// Still open after the wait.
    Unanswered,
    /// No dialog: the user's Run it on the approval card, which showed
    /// the same question, answered it.
    OnCard,
}

/// The `not_run` list of a file run that stopped between or inside its
/// parts (`all.unsent`), each with why; empty when it didn't stop. What
/// ran is never in it. `cause` is [`unsent_cause`]'s, the same one the
/// tab's rows give: after a refusal the first statement not run is the
/// refused one, said as such, never "failed".
fn unsent_json(statements: &[String], all: &FileRun, cause: jnana_query::Unsent) -> Vec<Value> {
    use jnana_query::Unsent;
    let Some(from) = all.unsent else { return Vec::new() };
    let timed_out = all.timed_out;
    let ran_ix = |ix: usize| all.ran.iter().any(|r| r.statement == Some(ix) && r.body != "pending");
    statements
        .iter()
        .enumerate()
        .skip(from - 1)
        .filter(|(ix, _)| !ran_ix(*ix))
        .enumerate()
        .map(|(i, (ix, s))| {
            let why = match cause {
                _ if all.connecting.is_some() => CONNECTING_AFTER_WHY,
                _ if timed_out => "not sent: the run was still going when wait_ms ended (call run_file again with statement: N)",
                Unsent::Refused if i == 0 => REFUSED_WHY,
                Unsent::Refused => "not sent: an earlier statement was refused, so the file run stopped there",
                Unsent::Failed => "not sent: an earlier statement failed, so the file run stopped there",
                Unsent::Connect => CONNECT_WHY,
                Unsent::Confirmation => "not sent: the file run stopped at a confirmation before its turn",
                Unsent::Stopped | Unsent::StoppedWaiting { .. } => "not sent: the file run was stopped before its turn",
            };
            json!({ "statement": ix + 1, "sql": s, "why": why })
        })
        .collect()
}

/// Lists in the file tab's Activity what [`unsent_json`] tells the agent,
/// so the two accounts name the same statements in the same order. The tab
/// lists what was left of the part it ran; the parts after it were never a
/// run of the tab's, so run_file lists them, in the same rows (keyed by
/// statement, so a row the tab already wrote is replaced, not repeated).
/// A refused statement has the refusal's own row and is not listed again.
/// When wait_ms ended, nothing failed: the statement running goes on and
/// the rows say the agent stopped waiting, never that the run stopped.
fn list_unsent_in_tab(file: &Entity<QueryTab>, statements: &[String], all: &FileRun, cx: &mut gpui_kit::App) {
    let Some(from) = all.unsent else { return };
    let total = statements.len();
    if all.timed_out {
        // `from` is the first statement (1-based) of the first part never
        // sent; the part before it is still running.
        let Some(after) = from.checked_sub(2) else { return };
        let running = all.ran.iter().find(|r| r.body == "pending").and_then(|r| r.statement).unwrap_or(after);
        let rest = total.saturating_sub(from - 1);
        file.update(cx, |f, cx| f.list_unsent(after, rest, jnana_query::Unsent::StoppedWaiting { running }, cx));
        return;
    }
    let why = unsent_cause(all, &file.read(cx).not_sent_notes());
    let first = unsent_json(statements, all, why)
        .iter()
        .find(|v| v["why"] != json!(REFUSED_WHY))
        .and_then(|v| v["statement"].as_u64())
        .map(|n| n as usize);
    // For Failed, Refused and Confirmation, the first statement not run
    // follows one that ran or was refused, so it is never statement 1: rows
    // list it and the rest. Two exceptions start at statement 1, with
    // nothing run: `Connect` (statement 1's SQL is already on the tab's
    // connect row, `show_driver_problem`; QA run 24d: none were listed) and
    // `Stopped` when the user stopped the run while it waited for its
    // connection (Esc; the tab writes no row for a stop of its own). Rows
    // list statements 2 to the end.
    match (first, why) {
        (Some(1), jnana_query::Unsent::Connect | jnana_query::Unsent::Stopped) => {
            file.update(cx, |f, cx| f.list_unsent(0, total.saturating_sub(1), why, cx));
        }
        (Some(n), _) if n >= 2 => {
            file.update(cx, |f, cx| f.list_unsent(n - 2, total - (n - 1), why, cx));
        }
        _ => {}
    }
}

/// Why a run that stopped (not one whose wait ended) left statements
/// unsent, the same on both sides: [`unsent_json`] tells the agent, the
/// tab's rows tell the user. Each specific cause needs its own evidence:
/// Jnana couldn't connect (nothing ran, and the tab's connect row says
/// so), a statement failed (an error among those that ran), Jnana refused
/// one (the tab's refusal row), or a confirmation stopped it (declined or
/// unanswered). Anything else (a stop by the user, a path not foreseen) is
/// only "stopped", which claims nothing more. QA run 24 found the panel
/// saying "stopped" where the agent was told the true cause; a default
/// naming a cause would be the same error the other way.
fn unsent_cause(all: &FileRun, notes: &[jnana_query::NotSentNote]) -> jnana_query::Unsent {
    use jnana_query::Unsent;
    let note = |key: &str| notes.iter().any(|n| n.key == key && !n.not_run);
    if all.ran.is_empty() && all.error_text.is_some() && note("connect") {
        Unsent::Connect
    } else if all.ran.iter().any(|r| r.body == "error") {
        Unsent::Failed
    } else if all.error_text.is_some() && note("refused") {
        Unsent::Refused
    } else if matches!(all.asked, Some(Asked::Declined | Asked::Unanswered)) {
        Unsent::Confirmation
    } else {
        Unsent::Stopped
    }
}

/// The step's last word while a part of its file still waits for the
/// connection; [`settle_when_ended`] replaces it once that wait ends.
const WAITING_OUTCOME: &str = "waiting for the connection";

/// run_file's answer when wait_ms ended while statements `first..=last`
/// (1-based) still waited for the connection: each listed with that status
/// (never in `not_run`: they may yet run), the run's status and message
/// saying so, never "running".
fn connecting_answer(out: &mut Value, statements: &[String], all: &FileRun, first: usize, last: usize) {
    let waiting: Vec<Value> = statements
        .iter()
        .enumerate()
        .take(last)
        .skip(first - 1)
        .map(|(ix, s)| json!({ "statement": ix + 1, "sql": s, "status": "waiting_for_connection", "message": CONNECTING_MESSAGE }))
        .collect();
    if let Some(ss) = out["statements"].as_array_mut() {
        ss.extend(waiting);
    }
    let which = if first == last { format!("statement {first} hasn't") } else { format!("statements {first} to {last} haven't") };
    let them = if first == last { "it" } else { "them" };
    let after = if out.get("not_run").is_some() { " The statements in not_run won't be sent by this call: call run_file again for them once the connection is open." } else { "" };
    out["status"] = json!("waiting_for_connection");
    out["running"] = json!(false);
    out["nothing_sent"] = json!(!all.ran.iter().any(|r| r.body != "pending"));
    out["waiting_for_connection"] = json!({ "first": first, "last": last });
    out["message"] = json!(format!(
        "wait_ms ended while Jnana was still connecting, so {which} started: nothing of {them} has been sent. It runs once the connection opens, unless the connect fails or the user stops waiting; the tab shows which.{after}"
    ));
}

/// When wait_ms ended inside a part, the statements after the slow one in
/// that part: never "not run" (they run once it finishes), each said as
/// such. Empty when the wait didn't end inside a part.
fn still_to_run(statements: &[String], all: &FileRun) -> Vec<Value> {
    let Some(end) = all.part_end.filter(|_| all.timed_out) else { return Vec::new() };
    // The slow one is the last the tab has a receipt for (running or done).
    let Some(slow) = all.ran.iter().filter_map(|r| r.statement).max() else { return Vec::new() };
    statements
        .iter()
        .enumerate()
        .take(end)
        .skip(slow + 1)
        .map(|(ix, s)| {
            json!({
                "statement": ix + 1,
                "sql": s,
                "status": "queued",
                "message": format!("Not sent yet: it runs when statement {} finishes (this part of the file continues).", slow + 1),
            })
        })
        .collect()
}

/// Each statement's `why` in `not_run` when the file's connection
/// couldn't be opened: nothing of the run reached a server.
const CONNECT_WHY: &str = "not sent: Jnana couldn't connect, so nothing in this run was sent";

/// Each `why` in `not_run` for the parts after one still waiting for its
/// connection when wait_ms ended: this call sends none of them.
const CONNECTING_AFTER_WHY: &str = "not sent: wait_ms ended while an earlier part of the file was still waiting for the connection, so this call sends nothing after it (call run_file again with statement: N once the connection is open)";

/// Each statement of the part still waiting for its connection when
/// wait_ms ended, in `statements` (never `not_run`: it may yet run).
const CONNECTING_MESSAGE: &str = "Not started: Jnana is still connecting, and nothing of it has been sent. It runs once the connection opens, unless the connect fails or the user stops waiting.";

/// The refused statement's own `why` in `not_run`.
const REFUSED_WHY: &str = "not sent: Jnana refused this statement (see error and the messages array in this answer), so nothing of it reached the server";

/// What one or more runs of a file tab left: receipts in order, Messages,
/// the last result shown, the first error.
#[derive(Default)]
struct FileRun {
    timed_out: bool,
    /// One part's run (run_once): wait_ms ended while the tab still waited
    /// for its connection, so nothing of the part started.
    waiting_for_connection: bool,
    /// One part's run (run_once): it waited for its connection and was then
    /// stopped (Esc) before it started; nothing of it was sent.
    stopped_waiting: bool,
    ran: Vec<Ran>,
    shown_ix: usize,
    result: Option<Value>,
    error_text: Option<String>,
    messages: Vec<Value>,
    asked: Option<Asked>,
    /// The agent's COMMIT that Confirm commits held (not sent).
    held: Option<jnana_query::HeldCommit>,
    /// The tab opened its own question after all (statement, 1-based, and
    /// the user's answer): never expected, said as it happened.
    dialog: Option<(usize, Asked)>,
    /// The first statement (1-based) of the parts never sent, when the run
    /// stopped between them.
    unsent: Option<usize>,
    /// The last statement (1-based) of the part still running when wait_ms
    /// ended: the statements after the slow one, up to here, still run.
    part_end: Option<usize>,
    /// The part (first and last statement, 1-based) that was still waiting
    /// for its connection when wait_ms ended: none of it started. The tab
    /// runs it once the connection opens (nothing, if the connect fails
    /// or the user stops waiting); the parts after it are never sent.
    connecting: Option<(usize, usize)>,
}

impl FileRun {
    /// Adds the next run's: its receipts after these, its result shown.
    /// Adds the next segment's run. A file run the tab stopped at a
    /// question keeps its earlier receipts and Messages on the tab, so what
    /// was already counted (the same file statement, the same message) is
    /// left out.
    fn add(&mut self, next: FileRun) {
        self.timed_out |= next.timed_out;
        let shown = next.ran.get(next.shown_ix).map(|r| r.statement);
        let mut fresh = Vec::new();
        for r in next.ran {
            if r.statement.is_none() || !self.ran.iter().any(|old| old.statement == r.statement) {
                fresh.push(r);
            }
        }
        self.ran.extend(fresh);
        if next.result.is_some() {
            self.result = next.result;
            if let Some(ix) = shown.and_then(|s| self.ran.iter().rposition(|r| r.statement == s)) {
                self.shown_ix = ix;
            }
        }
        self.error_text = self.error_text.take().or(next.error_text);
        for m in next.messages {
            if !self.messages.contains(&m) {
                self.messages.push(m);
            }
        }
        self.asked = next.asked.or(self.asked);
        self.held = next.held.or(self.held.take());
    }
}

/// The first of `statements` (index) that the tab's gate asks about before
/// it runs (no WHERE, DROP or TRUNCATE, one that commits by itself), as the
/// gate folds the transaction through them.
pub(super) fn first_confirm(statements: &[String], engine: jnana_db::Engine, mode: jnana_db::gate::Mode, prefs: jnana_db::gate::GatePrefs, state: jnana_db::gate::GateState) -> Option<(usize, Vec<jnana_db::Reason>)> {
    (0..statements.len()).find_map(|i| match jnana_db::gate::evaluate(mode, engine, prefs, state, jnana_db::gate::Source::Typed, &statements[..=i], "") {
        jnana_db::gate::Verdict::Confirm(reasons) => Some((i, reasons)),
        _ => None,
    })
}

/// What run_file says when no question was asked: Jnana's own questions
/// never apply to an agent's statement.
const NOT_ASKED: &str = "Jnana's own questions (no WHERE, TRUNCATE, a statement that commits by itself) never stop your statements: the write card or Always allow writes decides.";

/// Every reason the file tab's gate could ask about `stmt`, whatever the
/// transaction and switches then: sent with the statement as already
/// answered, so no question opens for an agent's statement.
fn possible_reasons(stmt: &str, engine: jnana_db::Engine) -> Vec<jnana_db::Reason> {
    let mut reasons = Vec::new();
    if let Some((verb, table)) = jnana_db::gate::unbounded_write(stmt) {
        reasons.push(jnana_db::Reason::UnboundedWrite { verb, table });
    }
    if jnana_db::safety::implicit_commit(stmt, engine) {
        reasons.push(jnana_db::Reason::ImplicitCommit { verb: jnana_db::gate::implicit_commit_verb(stmt), engine });
    }
    reasons
}

/// Runs file statement `which` (or the whole script) and waits for it, as
/// the tab shows it. `confirm`: the statement waits behind the tab's own
/// confirmation; while it is open the window is blocked (the request says
/// needs_user), and the user's answer is `asked`.
async fn run_once(file: &Entity<QueryTab>, which: Which, reason: &str, confirm: Option<Registered>, wait: Duration, window: gpui_kit::AnyWindowHandle, cx: &mut AsyncApp) -> Result<FileRun, AgentError> {
    // A run that starts and ends between two looks is still seen.
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let _seen = {
        let seen = seen.clone();
        cx.update(|cx| {
            cx.subscribe(file, move |_, e: &jnana_query::QueryTabEvent, _| {
                if matches!(e, jnana_query::QueryTabEvent::RunningChanged) {
                    seen.set(true);
                }
            })
        })
    };
    cx.update_window(window, |_, window, cx| {
        file.update(cx, |f, cx| {
            // History keeps the agent's reason with the run's name ("Why").
            f.set_next_run_reason(Some(reason.to_string()));
            match which.clone() {
                Which::Script => f.run_script(window, cx),
                Which::One(n) => f.run_statement_number(n, window, cx),
                Which::Range(a, b) => f.run_statements(a..=b, window, cx),
                Which::Answered(n, reasons) => f.run_statement_confirmed(n, reasons, window, cx),
            }
        })
    })
    .map_err(window_gone)?;
    let mut begun = Instant::now();
    let mut asked = None;
    // A run clears the tab's Messages when it starts, so the count before
    // says nothing: it ended once it was seen running and stopped, or it
    // never started (a confirmation the user declined).
    let mut started = false;
    // The run is waiting for its connection (connecting, or reconnecting
    // after a lost session): it has not started, and it has not ended
    // either. Counted as running, or a connect slower than the 2 s below
    // ended this part with nothing said and the next part was sent behind
    // it. The tab's own fact, never the connection's status: another tab
    // may be the one connecting, and a tab the user stopped waiting (Esc)
    // isn't waiting however long the connect takes.
    let mut waiting: bool;
    // It waited, and whether it began once the wait ended. A held run the
    // user stopped (Esc) ends with no row, no error and no RunningChanged
    // (query-owner: `cancel_by` drops it before anything else), so "began"
    // counts only a start seen after the last look that found it waiting.
    let (mut waited, mut began) = (false, false);
    let timed_out = loop {
        sleep(cx, Duration::from_millis(100)).await;
        waiting = cx.update(|cx| file.read(cx).is_waiting_for_connection());
        let busy = cx.update(|cx| file.read(cx).is_running());
        if waiting {
            waited = true;
            seen.set(false);
        } else if busy || seen.get() {
            began = true;
        }
        let running = waiting || busy;
        started |= running || seen.get();
        // The tab's confirmation is up (its own `confirming`): wait for the
        // user's answer.
        if asked.is_none()
            && let Some(r) = confirm.clone()
            && cx.update(|cx| file.read(cx).confirming().is_some())
        {
            let connection = cx.update(|cx| file.read(cx).connection(cx));
            super::prompts::register(file.entity_id(), super::prompts::Registered { connection, ..r }, cx);
            let open = Instant::now();
            while cx.update(|cx| file.read(cx).confirming().is_some()) && open.elapsed() < CONFIRM_WAIT {
                sleep(cx, Duration::from_millis(100)).await;
            }
            super::prompts::unregister(file.entity_id(), cx);
            let still = cx.update(|cx| file.read(cx).confirming().is_some());
            let answer = cx.update(|cx| file.read(cx).confirm_answer());
            asked = Some(match (still, answer) {
                (true, _) => Asked::Unanswered,
                (false, Some(jnana_query::ConfirmAnswer::Cancelled)) => Asked::Declined,
                (false, Some(_)) => Asked::Confirmed,
                (false, None) => Asked::Declined,
            });
            if asked != Some(Asked::Confirmed) {
                break false;
            }
            started = true;
            begun = Instant::now();
            continue;
        }
        // The question opened and was answered between two looks (QA run:
        // a Cancel that quick was lost, the answer said no question). The
        // tab clears its answer when a run of its own starts, so one here
        // is this run's.
        if asked.is_none() && confirm.is_some() {
            match cx.update(|cx| file.read(cx).confirm_answer()) {
                Some(jnana_query::ConfirmAnswer::Cancelled) => {
                    asked = Some(Asked::Declined);
                    break false;
                }
                Some(jnana_query::ConfirmAnswer::RunAnyway) => {
                    asked = Some(Asked::Confirmed);
                    started = true;
                    begun = Instant::now();
                    continue;
                }
                _ => {}
            }
        }
        if !running && (started || begun.elapsed() > Duration::from_secs(2)) {
            break false;
        }
        if begun.elapsed() > wait {
            break true;
        }
    };
    // Sent with the card's answer, no dialog: said as such, never "not
    // reached".
    if asked.is_none() && confirm.is_some() {
        match cx.update(|cx| file.read(cx).confirm_answer()) {
            Some(jnana_query::ConfirmAnswer::AnsweredBefore) => asked = Some(Asked::OnCard),
            _ => {}
        }
    }
    // Confirm commits held the agent's COMMIT: nothing after it is sent.
    let held = cx.update(|cx| file.read(cx).held_commit().cloned());
    Ok(cx.update(|cx| {
        let f = file.read(cx);
        let messages: Vec<Value> = f
            .messages()
            .iter()
            .map(|m| {
                json!({
                    "tone": match m.tone { Tone::Success => "ok", Tone::Error => "error", Tone::Warning => "warning", Tone::Unknown => "unknown", _ => "info" },
                    "title": m.title,
                    "body": m.body,
                })
            })
            .collect();
        let error_text = f.messages().iter().find(|m| m.tone == Tone::Error).map(|m| m.body.clone().unwrap_or_else(|| m.title.clone()));
        let (receipts, shown_ix) = f.output_receipts(cx);
        let grid_json = |grid: &Entity<gpui_kit::component::table::TableState<jnana_query::ResultsGrid>>| {
            let g = grid.read(cx).delegate();
            let rows = g.export_rows();
            let n = rows.len().min(RESULT_ROWS);
            let shown = rows.only(&(0..n).collect::<Vec<_>>());
            let empty = (g.row_count() == 0).then(|| g.empty_text().title);
            json!({ "rows": g.row_count(), "empty": empty, "tsv": shown.render(TextFormat::Tsv, &Default::default()), "truncated": g.row_count() > RESULT_ROWS || g.truncated() })
        };
        let result = f.shown_results().map(|grid| grid_json(&grid));
        let ran: Vec<Ran> = receipts
            .iter()
            .map(|r| Ran {
                statement: r.statement,
                sql: r.sql.clone(),
                elapsed_ms: r.elapsed.as_millis() as u64,
                body: r.body,
                rows: r.rows,
                affected: r.affected,
                error_text: r.error_text.clone(),
                position: r.error.as_ref().and_then(|e| e.position),
                result: r.grid.as_ref().map(grid_json),
                printed: printed_json(&r.output, &r.notices),
            })
            .collect();
        // A declined statement wasn't sent: the receipts on the tab are the
        // run before it (already counted), so only its Messages (what
        // wasn't run) are kept.
        let declined = matches!(asked, Some(Asked::Declined | Asked::Unanswered));
        // Still waiting for its connection when wait_ms ended: nothing of
        // this part started, so whatever the tab shows (an earlier run's
        // receipts, "Reconnecting…") is not this part's.
        // Held for its connection, then gone without starting or failing:
        // the user stopped it (Esc). Nothing of it was sent, and nothing
        // after it may be (it would run behind the user's stop).
        let stopped_waiting = waited && !waiting && !began && !timed_out && error_text.is_none();
        let none = declined || (timed_out && waiting) || stopped_waiting;
        FileRun {
            timed_out,
            waiting_for_connection: timed_out && waiting,
            stopped_waiting,
            ran: if none { Vec::new() } else { ran },
            shown_ix,
            result: if none { None } else { result },
            error_text: if none { None } else { error_text },
            messages: if (timed_out && waiting) || stopped_waiting { Vec::new() } else { messages },
            asked,
            held,
            dialog: None,
            unsent: None,
            part_end: None,
            connecting: None,
        }
    }))
}

/// What run_file starts, given `statement` (one, 1-based) or the whole
/// file: each statement the gate could ask about alone, sent as already
/// answered (no question for an agent's statement), and the statements
/// between them in one go; a file with none runs as a script.
fn plan_segments(statement: Option<usize>, statements: &[String], engine: jnana_db::Engine) -> Vec<Which> {
    let reasons = |n: usize| statements.get(n.wrapping_sub(1)).map(|s| possible_reasons(s, engine)).unwrap_or_default();
    let at = |n: usize| {
        let r = reasons(n);
        if r.is_empty() { Which::One(n) } else { Which::Answered(n, r) }
    };
    if let Some(n) = statement {
        return vec![at(n)];
    }
    let asks: Vec<usize> = (1..=statements.len()).filter(|n| !reasons(*n).is_empty()).collect();
    if asks.is_empty() {
        return vec![Which::Script];
    }
    // The statements between them in one go: none of them can ask.
    let mut out = Vec::new();
    let mut from = 1;
    for k in asks {
        if k > from {
            out.push(Which::Range(from, k - 1));
        }
        out.push(at(k));
        from = k + 1;
    }
    if from <= statements.len() {
        out.push(Which::Range(from, statements.len()));
    }
    out
}

/// Runs `segments` in turn on the file tab, stopping at a timeout, an
/// error, or a question the user didn't answer with Run anyway. A
/// statement sent as answered opens no question; should the tab ask
/// anyway, it waits with the window blocked for agents (prompts) until the
/// user answers, and that answer is said.
#[allow(clippy::too_many_arguments)]
async fn run_segments(
    file: &Entity<QueryTab>,
    segments: Vec<Which>,
    statements: &[String],
    request: Option<String>,
    name: &str,
    reason: &str,
    wait: Duration,
    window: gpui_kit::AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Result<FileRun, AgentError> {
    let mut all = FileRun::default();
    let first_of = |w: &Which| match w {
        Which::Script => 1,
        Which::One(n) | Which::Answered(n, _) | Which::Range(n, _) => *n,
    };
    let mut segments = segments.into_iter();
    while let Some(which) = segments.next() {
        let at = match &which {
            Which::One(n) | Which::Answered(n, _) => Some(*n),
            _ => None,
        };
        let confirm = at.map(|n| Registered {
            request: request.clone(),
            tab: name.to_string(),
            statement: statements.get(n - 1).cloned().unwrap_or_default(),
            file: true,
            connection: None,
        });
        let start = first_of(&which);
        let end = match &which {
            Which::Script => statements.len(),
            Which::One(n) | Which::Answered(n, _) => *n,
            Which::Range(_, b) => *b,
        };
        let one = run_once(file, which, reason, confirm, wait, window, cx).await?;
        if one.waiting_for_connection {
            // Nothing of this part started: it waits for the connection, and
            // nothing after it is sent behind it (stopped below, like any
            // wait that ended).
            all.connecting = Some((start, end));
        } else if one.timed_out {
            // This part goes on after wait_ms: what follows the slow
            // statement in it still runs (QA run 24).
            all.part_end = Some(end);
        }
        if let (Some(n), Some(a @ (Asked::Confirmed | Asked::Declined | Asked::Unanswered))) = (at, one.asked) {
            all.dialog = Some((n, a));
        }
        // Stopped while it waited for its connection: none of this part was
        // sent, so the list starts at its first, like a failure's.
        let failed = (one.error_text.is_some() && !one.timed_out && one.held.is_none()) || one.stopped_waiting;
        let stop = one.timed_out
            || one.stopped_waiting
            || one.error_text.is_some()
            || one.held.is_some()
            || one.asked.is_some_and(|a| !matches!(a, Asked::Confirmed | Asked::OnCard));
        all.add(one);
        if stop {
            // A failure or a refusal stops the run inside this part too: the
            // statements after it here were never sent either, so the list
            // starts at this part's first (those that ran are left out of it
            // by the answer). Before phase 23 it started at the next part,
            // and a refusal partway through a Run file listed nothing.
            all.unsent = if failed { Some(start) } else { segments.next().map(|w| first_of(&w)) };
            break;
        }
    }
    Ok(all)
}

/// A receipt's DBMS_OUTPUT lines and notices, `None` when it has neither.
fn printed_json(output: &[String], notices: &[jnana_db::Notice]) -> Option<Value> {
    if output.is_empty() && notices.is_empty() {
        return None;
    }
    let notices: Vec<Value> = notices
        .iter()
        .map(|n| json!({ "severity": n.severity, "message": n.message, "detail": n.detail, "hint": n.hint }))
        .collect();
    Some(json!({ "output": output, "notices": notices }))
}

/// What a file run starts.
#[derive(Clone, Debug)]
enum Which {
    Script,
    /// One statement (1-based).
    One(usize),
    /// Statements a..=b (1-based) in one go: the tab stops at the first it
    /// asks about, and nothing after it runs.
    Range(usize, usize),
    /// One statement sent with every reason the tab could ask about
    /// already answered: no question for an agent's statement.
    Answered(usize, Vec<jnana_db::Reason>),
}

/// How long a file run waits for the user's answer to the tab's
/// confirmation, as for an approval card.
const CONFIRM_WAIT: Duration = Duration::from_secs(10 * 60);

/// `run_file`'s answer when statement `k` (1-based) needed the tab's
/// confirmation: `confirmation` (the statement, the user's answer), the
/// statements after it (`not_run`: they never run unless the agent calls
/// again), and `status` declined or no_answer when it didn't run.
fn file_confirm_outcome(out: &mut Value, k: usize, sql: &str, asked: Option<Asked>, k_ran: bool, mut not_run: Vec<String>) {
    // What the answer says is what happened: a statement that ran is never
    // in not_run, and a question that never opened isn't "not reached"
    // when the statement ran anyway.
    let answer = match (asked, k_ran) {
        (Some(Asked::Confirmed), _) => "run_anyway",
        (Some(Asked::Declined), _) => "cancel",
        (Some(Asked::Unanswered), _) => "none",
        (Some(Asked::OnCard), _) => "approved_on_card",
        (None, true) => "not_asked",
        // An earlier statement stopped the file: it was never asked.
        (None, false) => "not_reached",
    };
    // Each not_run with why (explore-pg trace: bare strings, though the
    // description promises why).
    let after = match asked {
        Some(Asked::OnCard | Asked::Confirmed) | None if k_ran => "after the statement Jnana asks about: the file run stops there, so it didn't run (call run_file again with statement: N)",
        None => "an earlier statement stopped the file run before it",
        _ => "after the statement Jnana asked about: a question stops the file run, whatever the answer",
    };
    let mut not_run: Vec<Value> = not_run.drain(..).map(|s| json!({ "sql": s, "why": after })).collect();
    if !k_ran && !matches!(asked, Some(Asked::Confirmed | Asked::OnCard)) {
        let why = match asked {
            Some(Asked::Declined) => "Jnana asked the user about it and they cancelled",
            Some(Asked::Unanswered) => "Jnana's question on it is still open",
            _ => "an earlier statement stopped the file run before it",
        };
        not_run.insert(0, json!({ "statement": k, "sql": sql, "why": why }));
    }
    let by = match asked {
        Some(Asked::Confirmed | Asked::Declined | Asked::Unanswered) => json!("dialog"),
        Some(Asked::OnCard) => json!("card"),
        None => Value::Null,
    };
    out["confirmation"] = json!({ "statement": k, "sql": sql, "answer": answer, "by": by });
    if asked.is_none() && k_ran {
        out["confirmation"]["note"] = json!("Jnana expected to ask the user about this statement, but the file tab ran it without a question.");
    }
    let rest = if not_run.is_empty() { String::new() } else { " The statements in not_run didn't run: call run_file again for them (statement: N).".to_string() };
    match asked {
        Some(Asked::Declined) => {
            out["status"] = json!("declined");
            out["message"] = json!(format!("Statement {k} needed the user's confirmation, and they cancelled it.{rest}"));
        }
        Some(Asked::Unanswered) => {
            out["status"] = json!("no_answer");
            out["message"] = json!(format!("Statement {k} waits for the user's confirmation in Jnana; it hasn't run.{rest}"));
        }
        Some(Asked::Confirmed) => {
            out["confirmed"] = json!(true);
            if !rest.is_empty() {
                out["message"] = json!(format!("The user confirmed statement {k}, and it ran.{rest}"));
            }
        }
        Some(Asked::OnCard) => {
            out["confirmed"] = json!(true);
            out["message"] = json!(format!("The user approved statement {k} on the approval card, which showed Jnana's question, and it ran.{rest}"));
        }
        None => {}
    }
    out["not_run"] = json!(not_run);
}

/// `run_file`'s `transaction`, as run's: the file session's open one, with
/// this `file` (waiting for the user: `next` wait_transaction, `next_args`
/// `{file}`), or `{open: false}`.
fn file_transaction(txn: Option<Value>, file: u64) -> Value {
    let Some(mut txn) = txn else { return json!({ "open": false }) };
    // Its next call names this file: wait_transaction { file }.
    txn["file"] = json!(file);
    if txn["next"] == json!("wait_transaction") {
        txn["next_args"] = json!({ "file": file });
    }
    // Nothing to save in it (0 writes, or aborted): the agent ends it, in
    // the file's own session, with wait_transaction's rollback (no card).
    if txn["next"] == json!("ROLLBACK") {
        txn["how"] = json!("wait_transaction with rollback: true rolls back the file's transaction now, without a card.");
        txn["next_args"] = json!({ "tool": "wait_transaction", "file": file, "rollback": true });
    }
    txn
}

/// One statement of a file run, as the tab's receipt tells it.
#[derive(Clone, Debug)]
struct Ran {
    /// The file statement (0-based) it came from.
    statement: Option<usize>,
    sql: String,
    elapsed_ms: u64,
    /// "pending", "rows", "affected" or "error".
    body: &'static str,
    rows: Option<usize>,
    affected: Option<u64>,
    /// Its own error (each failed statement's, not only the first), as
    /// text without POSITION, and the position (0-based) in its SQL.
    error_text: Option<String>,
    position: Option<usize>,
    /// Its own result grid, cut as in run.
    result: Option<Value>,
    /// What it printed (Oracle DBMS_OUTPUT) and the server's notices.
    printed: Option<Value>,
}

/// The file line (1-based) file statement `ix` (0-based) starts on: its
/// first line of SQL, past blank lines and comments above it (its name).
fn statement_line(text: &str, ix: usize, engine: jnana_db::Engine) -> Option<usize> {
    let r = jnana_db::sql::split_with_ranges(text, engine).into_iter().nth(ix)?;
    let mut at = r.start;
    for line in text.get(r.start..r.end)?.split_inclusive('\n') {
        let t = line.trim();
        if !(t.is_empty() || t.starts_with("--")) {
            at += line.len() - line.trim_start().len();
            break;
        }
        at += line.len();
    }
    Some(text[..at.min(text.len())].matches('\n').count() + 1)
}

/// The name above file statement `ix` (0-based) in `text`, if it has one.
fn name_in_file(text: &str, ix: usize, engine: jnana_db::Engine) -> Option<String> {
    let r = jnana_db::sql::split_with_ranges(text, engine).into_iter().nth(ix)?;
    match jnana_db::names::above(text, r.start, engine).0 {
        jnana_db::names::Above::Jnana(n) => Some(n),
        _ => None,
    }
}

/// The error of a failed file statement in run's shape: `code`,
/// `message` (the server's words, without the driver's POSITION line),
/// `db_code`/`sqlstate`/`detail`/`db_hint` and `position` (line and
/// column in the statement) when the server gave them.
fn file_error(text: &str) -> Value {
    let text = jnana_db::error::without_position(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut e = json!({ "code": "db_error", "message": text.trim_end() });
    if let Some(parts) = super::tools::db_error_of(&lines) {
        super::tools::add_error_parts(&mut e, &parts);
    }
    e
}

/// `run_file`'s answer: one entry per statement that ran (its name from
/// the file, status, rows or rows changed, message, time; the result
/// shown, cut as in run, on its own entry), `status` (`failed` with the
/// first error in run's shape), and the tab's Messages.
#[allow(clippy::too_many_arguments)]
fn run_file_answer(
    step: u32,
    timed_out: bool,
    ran: &[Ran],
    shown: usize,
    result: Option<Value>,
    error_text: Option<&str>,
    messages: Vec<Value>,
    file_text: &str,
    engine: jnana_db::Engine,
) -> Value {
    let mut error: Option<Value> = None;
    let statements: Vec<Value> = ran
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let name = r.statement.and_then(|ix| name_in_file(file_text, ix, engine));
            let status = match r.body {
                "pending" => "running",
                "error" => "failed",
                _ => "done",
            };
            // Its own error when the receipt has one; else the tab's (the
            // first error).
            let own_error = r.error_text.as_deref().or(if error.is_none() { error_text } else { None });
            let message = match (r.body, r.rows, r.affected) {
                ("rows", Some(n), _) => Some(format!("{n} row{}", if n == 1 { "" } else { "s" })),
                ("affected", _, Some(n)) => Some(format!("{n} row{} changed", if n == 1 { "" } else { "s" })),
                ("error", _, _) => own_error.map(|t| jnana_db::error::without_position(t).lines().next().unwrap_or_default().to_string()),
                _ => None,
            };
            let mut v = json!({
                "statement": r.statement.map(|ix| ix + 1),
                "name": name,
                "sql": r.sql,
                "status": status,
                "rows": r.rows,
                "rows_changed": r.affected,
                "message": message,
                "elapsed_ms": r.elapsed_ms,
            });
            if r.body == "error"
                && let Some(text) = own_error
            {
                let mut e = file_error(text);
                // Characters before the spot (0-based): the receipt's is;
                // the driver's (POSITION) is 1-based.
                let at = r
                    .position
                    .or_else(|| super::tools::db_error_of(&text.lines().collect::<Vec<_>>()).and_then(|p| p.position).map(|p| p.saturating_sub(1)))
                    // MySQL / MariaDB say where by its text: "near 'SELEC 1'".
                    .or_else(|| near_offset(text, &r.sql));
                let first = r.statement.and_then(|ix| statement_line(file_text, ix, engine));
                if let Some(at) = at {
                    let (line, column) = super::tools::line_column(&r.sql, at);
                    e["position"] = json!({ "line": line, "column": column, "exact": true });
                    // Where that is in the file (its line, as the editor numbers it).
                    if let Some(first) = first {
                        e["position"]["file_line"] = json!(first + line - 1);
                    }
                } else if let Some(first) = first {
                    // The database gave no spot (Oracle's ORA-00900 has
                    // none): the statement's first line, said as such (live
                    // Oracle retest: no file_line or position at all).
                    e["position"] = json!({ "line": 1, "column": null, "exact": false, "file_line": first, "note": "The database didn't say where in the statement; this is the statement's first line." });
                }
                if let Some(first) = first {
                    e["file_line"] = e["position"]["file_line"].clone();
                    e["statement_line"] = json!(first);
                }
                v["error"] = e.clone();
                if error.is_none() {
                    error = Some(e);
                }
            }
            if let Some(p) = &r.printed {
                v["output"] = p["output"].clone();
                v["notices"] = p["notices"].clone();
            }
            if let Some(rows) = &r.result {
                v["result"] = rows.clone();
            } else if i == shown && r.body == "rows" {
                v["result"] = result.clone().unwrap_or(Value::Null);
            }
            v
        })
        .collect();
    let failed = statements.iter().filter(|s| s["status"] == "failed").count();
    // QA Run 11: some failed and some ran: said so at the top, never just
    // "failed" or "done".
    let status = if timed_out {
        "running"
    } else if failed > 0 && failed < statements.len() {
        "completed_with_errors"
    } else if failed > 0 {
        "failed"
    } else {
        "done"
    };
    let failed_message = statements.iter().find(|s| s["status"] == "failed").map(|s| {
        let total = statements.len();
        let noun = if total == 1 { "statement" } else { "statements" };
        let why = s["error"]["message"].as_str().map(|m| format!(": {}", m.trim())).unwrap_or_default();
        format!("{failed} of {total} {noun} failed{why}")
    });
    let names: Vec<Value> = statements.iter().map(|s| s["name"].clone()).collect();
    let mut out = json!({
        "step": step,
        "status": status,
        "running": timed_out,
        "failed": failed,
        "statements": statements,
        "names": names,
        "messages": messages,
        "result": result,
    });
    if let Some(m) = failed_message {
        out["message"] = json!(m);
    }
    if let Some(e) = error {
        out["error"] = e;
    } else if let Some(text) = error_text.filter(|_| ran.is_empty()) {
        // Refused before any statement ran: the tab's own words.
        out["status"] = json!("failed");
        out["failed"] = json!(1);
        out["error"] = json!({ "code": "refused", "message": text });
    }
    out
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let file = json!({
        "type": ["integer", "string"],
        "description": "A file: its handle (f1) or id (from open_file or list_tabs), path, file name or tab title. Default: the latest you opened.",
    });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    vec![
        json!({
            "name": "open_file",
            "description": "Opens a .sql file in the connection's Jnana folder in a query tab, in front, with a strip saying you work there; creates it with text when it doesn't exist. Or, with file instead of path, starts working in a tab the user has open (a query, scratch or table tab; see list_tabs). With neither, opens a new untitled query tab on your connection (path null; save_file later needs a path). The user can type in it too. With text, name: one per statement, written above each as its -- jnana: comment (Jnana names any you leave out). Returns its id, numbered text and each query's name.",
            "inputSchema": { "type": "object", "properties": {
                "path": { "type": "string", "description": "A name inside the connection's Jnana folder, like fixes/orders.sql" },
                "file": file,
                "text": { "type": "string", "description": "The new file's text (only when it is created)" },
                "name": super::names::schema(),
                "terminal": { "type": ["integer", "string"], "description": "One of your terminals; its connection is the file's. Default: the latest." },
                "reason": reason,
            } },
        }),
        json!({
            "name": "read_file",
            "description": "A file's text with 1-based line numbers, unsaved changes included: one you opened, or any the user has open. queries lists each statement with its line and name (its -- jnana: comment; label is Query N for one without a name).",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "since_version": { "type": "string", "description": "A version from an earlier read_file or edit_file: changed_since says whether the text changed since then (default: since your last read or edit of this file). Every answer has the text's version; user_typing is true while the user's cursor is in the editor and the text moved since you last saw it." },
            } },
        }),
        json!({
            "name": "edit_file",
            "description": "Replaces lines start_line..end_line (1-based, inclusive) of a file you opened with text; end_line = start_line - 1 inserts before start_line; empty text deletes. The lines are scrolled to and selected first, then changed through the editor: one ⌘Z undoes it, and the new lines stay selected. Read the file again before the next edit if the user may have typed. name: one for each statement in text (a list for several); Jnana writes it above the query and names any you leave out. A name the user gave the query is kept (\"kept the user's name\"), as is another comment above it (\"kept the existing comment\"); names answers which. saving: autosave's write is pending; unsaved stays true until it lands.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "start_line": { "type": "integer" }, "end_line": { "type": "integer" }, "text": { "type": "string" }, "name": super::names::schema(), "reason": reason,
                "expect_version": { "type": "string", "description": "The version (from read_file) your line numbers come from: refused (bad_args) if the text changed since, so read it again. The answer gives the new version, written (exactly what is there now), added (its lines) and name_lines_added (Jnana's -- jnana: lines among them). Your text is kept as sent: a statement that shares a line with the one before gets no name line." },
            }, "required": ["start_line", "text"] },
        }),
        json!({
            "name": "save_file",
            "description": "Saves a file you opened (files also save by themselves shortly after an edit).",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason } },
        }),
        json!({
            "name": "run_file",
            "description": "Runs a file you opened in its tab, as the user's Run file would (or one statement of it, 1-based), after scrolling to and selecting what runs. Jnana's own questions (no WHERE, TRUNCATE, a statement that commits by itself) never stop your statements: the write card or Always allow writes decides, and the file runs to its end (confirmation.answer not_asked). A failure, Jnana refusing a statement (nothing of it sent), or wait_ms ending, stops the run: what was never sent is in not_run, each with why (a refused statement says so); a statement that ran is never in not_run. While any question for the user is open in the window, other calls that act are refused with user_prompt_open. Refused on a read-only connection; there run its reads in your terminal instead. Reads run at once. Files can't be dry-run yet, so when what runs writes, the user is asked first (unless they always allow your writes here) on one write card in your terminal on this connection (open_terminal there first), before anything in the file runs: it covers every write you chose. Allow runs the file as above; Deny or Esc runs nothing at all, its reads included: status declined, no_answer or cancelled, card_covered (what the card covered) and not_run (every statement, each with why). A statement no server can parse (no statement verb) gets no card: the server's error comes back. name: one per statement that runs (a list for the whole file, null for one that already has a -- jnana: name); Jnana writes each above its statement before the run and names any you leave out. Returns status (done; failed when every statement that ran failed; completed_with_errors when some did; running; or waiting_for_connection when wait_ms ended while Jnana was still connecting: the statements waiting list status waiting_for_connection, none of them has started or been sent, they run once the connection opens unless the connect fails or the user stops waiting, and nothing after them is sent), failed (how many) and message (\"1 of 3 statements failed: …\") and, when a statement failed, error as run gives it (code, message, sqlstate/db_code, position, db_hint); statements: one entry per statement that ran, with its name, status, rows or rows_changed, message and elapsed_ms (the shown result's first 50 rows as TSV on its entry); names in order; messages (what Jnana said about the run: tone, title, body); naming (what happened to each name); and transaction as run gives it ({open: false} when none is open; when its writes wait for the user's Commit, call wait_transaction with this file).",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "statement": { "type": "integer" }, "wait_ms": { "type": "integer" }, "name": super::names::schema(), "reason": reason,
            }, "required": ["reason"] },
        }),
        json!({
            "name": "release_file",
            "description": "Gives a file tab you opened or adopted (the user's scratch, say) back to the user when you are done with it: it is theirs again (list_tabs: opened_by the user), its agent strip gives way to \"Yours · {you} released this file at 15:20. Its edits stay; undo them with ⌘Z.\", the release is a step in Activity (step in the answer), and you no longer edit or run it. Your edits stay. A tab you still work in stays yours until you release it or your session ends.",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason }, "required": ["file"] },
        }),
        json!({
            "name": "open_table",
            "description": "Opens a table's tab (as the sidebar does), in front, held by you: table_query, table_read, table_mark and table_edit then work in it, and the user can filter, sort and edit too. One tab per table and connection: an open one is reused. Needs access to the connection. Returns step, handle, table, rows shown (truncated when more) and columns.",
            "inputSchema": { "type": "object", "properties": {
                "table": { "type": "string", "description": "schema.name, or name" },
                "connection": { "type": "string", "description": "The connection's name or id. Default: your terminal's." },
                "reason": reason,
            }, "required": ["table"] },
        }),
        json!({
            "name": "delete_file",
            "description": "Asks the user to delete a file they keep, like a write: a card in the file's tab (opened to ask when it isn't open), Don't delete or Delete; Always allow never covers it. Delete moves the file to the system Trash. Answers status deleted, declined or no_answer, with the path. A file with unsaved changes, or one the user is typing in, is refused (unsaved_changes), nothing asked.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "path": { "type": "string", "description": "A file in the connection's Jnana folder, like reports/old_totals.sql" },
                "wait_ms": { "type": "integer", "description": "How long to wait for the user's answer (default 120000); past it, no_answer." },
                "reason": reason,
            } },
        }),
        json!({
            "name": "move_file",
            "description": "Moves a .sql file into another folder of the connection's Jnana folder, keeping its name, as the user's Move to… in Scripts does: the file shows in its tab, in front, the move is a step in Activity, and its open tabs follow it. folder is relative to the Jnana folder (\"\" for the Jnana folder itself); a folder that doesn't exist yet is made (created_folder: true). Refused (nothing moves): a file outside the Jnana folder, a table tab's script, the folder it is already in, a file of that name already there, a file another agent works in (not_yours), a file that is running (busy). Returns step, status moved, from and to (relative), path, handle and file.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "path": { "type": "string", "description": "A file in the connection's Jnana folder, like reports/old_totals.sql (instead of file)" },
                "folder": { "type": "string", "description": "Where it goes, relative to the Jnana folder, like reports/daily" },
                "connection": { "type": "string", "description": "With path: the connection's name or id. Default: your terminal's." },
                "reason": reason,
            }, "required": ["folder"] },
        }),
        json!({
            "name": "rename_file",
            "description": "Renames a .sql file in its folder, as the user's Rename in Scripts does (.sql is added when new_name has no extension): the file shows in its tab, in front, the rename is a step in Activity, and its open tabs follow it. Refused (nothing changes): a file outside the connection's Jnana folder, a table tab's script, a name with a slash, a name already taken in that folder, a file another agent works in (not_yours), a file that is running (busy). Returns step, status renamed, from and to (relative), path, handle and file.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "path": { "type": "string", "description": "A file in the connection's Jnana folder, like reports/old_totals.sql (instead of file)" },
                "new_name": { "type": "string", "description": "Its new name, like weekly_totals.sql" },
                "connection": { "type": "string", "description": "With path: the connection's name or id. Default: your terminal's." },
                "reason": reason,
            }, "required": ["new_name"] },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Code, edit_args, file_in, name_author, pick_table, written_names};
    use serde_json::json;
    use std::path::Path;

    /// QA Run 23 defect 4, one layer down: a name Jnana generated for a
    /// statement the agent left unnamed is recorded as Jnana's, as the agent
    /// is told (`named_by: jnana`); the agent's own by its registered name.
    #[test]
    fn a_name_is_recorded_by_whoever_the_agent_was_told_named_it() {
        use jnana_db::history::NamedBy;
        let jnana = vec!["Count of open orders".to_string()];
        assert_eq!(name_author("Count of open orders", "LedgerBot", &jnana), NamedBy::Jnana);
        assert_eq!(name_author("Refunds this week", "LedgerBot", &jnana), NamedBy::Agent("LedgerBot".into()));
    }

    /// QA Run 23 defect 4: a new file's names are recorded with who wrote
    /// each, as the agent was told: its own names the agent's, the ones
    /// Jnana filled in Jnana's. None is left for a run to store as the
    /// user's.
    #[test]
    fn a_new_files_names_are_recorded_as_the_agent_was_told() {
        use super::super::names::{NamedBy, fill, only_names, write_into};
        let engine = jnana_db::Engine::Postgres;
        let given = "select count(*) from orders;\nselect * from refunds;\n";
        let args = json!({ "name": ["Open orders"] });
        let filled = fill(&args, given, engine).unwrap();
        let (text, _) = write_into(given, &only_names(&filled), engine);
        let recorded = written_names(&text, &filled, engine);
        assert_eq!(recorded.len(), 2, "{recorded:?}");
        assert_eq!((recorded[0].1.as_str(), recorded[0].2), ("Open orders", NamedBy::Agent));
        assert_eq!(recorded[1].2, NamedBy::Jnana, "Jnana's name stays Jnana's");
        assert!(recorded[0].0.contains("from orders"), "with the statement it names");
    }

    /// QA blocker: `open_table("orders")` opened `"".orders`. A name alone
    /// is the current schema's, else the only schema's; missing or
    /// ambiguous is refused and no tab opens.
    #[test]
    fn a_table_name_alone_resolves_to_one_schema() {
        let objects: Vec<(String, String)> = [("public", "orders"), ("audit", "orders"), ("audit", "log")].iter().map(|(s, n)| (s.to_string(), n.to_string())).collect();
        assert_eq!(pick_table(&objects, "orders", Some("public")).unwrap(), ("public".into(), "orders".into()));
        assert_eq!(pick_table(&objects, "ORDERS", Some("audit")).unwrap(), ("audit".into(), "orders".into()));
        assert_eq!(pick_table(&objects, "log", Some("public")).unwrap(), ("audit".into(), "log".into()), "only one schema has it");
        assert_eq!(pick_table(&objects, "audit.orders", Some("public")).unwrap(), ("audit".into(), "orders".into()));
        assert_eq!(pick_table(&objects, "\"public\".\"orders\"", None).unwrap(), ("public".into(), "orders".into()));
        let two = pick_table(&objects, "orders", Some("shop")).unwrap_err();
        assert_eq!(two.code, Code::BadArgs);
        assert!(two.message.contains("several schemas (public, audit)"), "{}", two.message);
        let none = pick_table(&objects, "refunds", Some("public")).unwrap_err();
        assert_eq!(none.code, Code::BadArgs);
        assert!(none.message.contains("No table or view refunds in public"), "{}", none.message);
        assert!(pick_table(&objects, "sales.orders", None).is_err());
    }

    /// QA pass 2: a name alone never becomes `"".orders`; with no session
    /// it means the connection's default schema.
    #[test]
    fn the_default_schema_is_never_empty() {
        use jnana_db::{ConnectionProfile, Engine};
        assert_eq!(super::default_schema(&ConnectionProfile::new(Engine::Postgres)), "public");
        let mut oracle = ConnectionProfile::new(Engine::Oracle);
        oracle.user = "jnana".into();
        assert_eq!(super::default_schema(&oracle), "JNANA");
        let mut maria = ConnectionProfile::new(Engine::MySql);
        maria.database = "shop".into();
        assert_eq!(super::default_schema(&maria), "shop");
    }

    #[test]
    fn mysql_near_text_gives_the_position() {
        let m = "ERROR 1064 (42000): You have an error in your SQL syntax; check the manual that corresponds to your MariaDB server version for the right syntax to use near 'SELEC 1' at line 1";
        assert_eq!(super::near_offset(m, "SELEC 1"), Some(0));
        assert_eq!(super::near_offset(m, "-- x\nSELEC 1"), Some(5));
        assert_eq!(super::near_offset("near '' at line 1", "x"), None);
    }

    #[test]
    fn files_stay_in_the_folder() {
        let folder = Path::new("/j/Shop");
        assert_eq!(file_in(folder, "fixes/orders").unwrap(), Path::new("/j/Shop/fixes/orders.sql"));
        assert_eq!(file_in(folder, "a.SQL").unwrap(), Path::new("/j/Shop/a.SQL"));
        assert_eq!(file_in(folder, "/j/Shop/b.sql").unwrap(), Path::new("/j/Shop/b.sql"));
        for bad in ["../x.sql", "/etc/passwd", ""] {
            let e = file_in(folder, bad).unwrap_err();
            assert_eq!((e.code, e.hint.as_deref()), (Code::BadArgs, Some("argument: path")), "{bad}");
        }
    }

    #[test]
    fn edit_file_names_the_missing_argument() {
        let e = edit_args(&json!({ "text": "x" })).unwrap_err();
        assert_eq!((e.code, e.hint.as_deref()), (Code::BadArgs, Some("argument: start_line")));
        let e = edit_args(&json!({ "start_line": 2 })).unwrap_err();
        assert_eq!((e.code, e.hint.as_deref()), (Code::BadArgs, Some("argument: text")));
        assert_eq!(edit_args(&json!({ "start_line": 2, "text": "" })).unwrap(), (2, 2, String::new()));
    }

    use super::{Ran, file_transaction, names_in, reconcile_naming, run_file_answer, save_answer, unterminated_above};
    use jnana_db::Engine;

    /// SQL appended under a statement without ; would run into it.
    #[test]
    fn an_insert_under_an_unterminated_statement_is_refused() {
        let text = "SELECT 1;\nSELECT name FROM customers\n";
        assert_eq!(unterminated_above(text, text.len(), Engine::Postgres), Some(2));
        let ended = "SELECT 1;\nSELECT name FROM customers;\n";
        assert_eq!(unterminated_above(ended, ended.len(), Engine::Postgres), None);
        // Inside a statement (an edit within it): not this check's.
        assert_eq!(unterminated_above(text, 12, Engine::Postgres), None);
        assert_eq!(unterminated_above("", 0, Engine::Postgres), None);
        let plsql = "BEGIN NULL; END;\n/\n";
        assert_eq!(unterminated_above(plsql, plsql.len(), Engine::Oracle), None);
    }

    /// The names report reads the file back: a name written is "written".
    #[test]
    fn the_naming_report_matches_the_file() {
        let text = "SELECT 1;\n\n-- jnana: Typo\nSELEC 1;\n";
        let found = names_in(text, 10..text.len(), Engine::Postgres);
        assert_eq!(found, vec![json!({ "line": 4, "name": "Typo" })]);
        let mut naming = vec![json!({ "name": "Typo", "result": "not named (a command)" })];
        reconcile_naming(&mut naming, &found);
        assert_eq!(naming[0]["result"], "written");
    }

    /// A failed file statement: status failed and run's error shape.
    #[test]
    fn run_file_says_a_sql_error() {
        let ran = [Ran { statement: Some(0), sql: "SELEC 1".into(), elapsed_ms: 3, body: "error", rows: None, affected: None, error_text: None, position: None, result: None, printed: None }];
        let text = "ERROR 42601: syntax error at or near \"SELEC\"\nPOSITION: 1";
        let out = run_file_answer(4, false, &ran, 0, None, Some(text), vec![], "-- jnana: Typo\nSELEC 1;\n", Engine::Postgres);
        assert_eq!((out["status"].as_str(), out["failed"].as_u64()), (Some("failed"), Some(1)));
        assert_eq!(out["error"]["sqlstate"], "42601");
        assert!(!out["error"]["message"].as_str().unwrap().contains("POSITION"));
        // POSITION 1 is the first character; the file line is past the name.
        assert_eq!(out["error"]["position"], json!({ "line": 1, "column": 1, "exact": true, "file_line": 2 }));
        assert_eq!(out["statements"][0]["name"], "Typo");
        assert_eq!(out["names"], json!(["Typo"]));
    }

    /// One entry per statement, with its name, rows and time.
    #[test]
    fn run_file_lists_every_statement() {
        let ran = [
            Ran { statement: Some(0), sql: "UPDATE t SET a = 1 WHERE false".into(), elapsed_ms: 2, body: "affected", rows: None, affected: Some(0), error_text: None, position: None, result: None, printed: None },
            Ran { statement: Some(1), sql: "SELECT 42".into(), elapsed_ms: 1, body: "rows", rows: Some(1), affected: None, error_text: None, position: None, result: None, printed: None },
        ];
        let text = "-- jnana: Nothing\nUPDATE t SET a = 1 WHERE false;\n-- jnana: Answer\nSELECT 42;\n";
        let shown = json!({ "rows": 1, "tsv": "42" });
        let out = run_file_answer(1, false, &ran, 1, Some(shown.clone()), None, vec![], text, Engine::Postgres);
        assert_eq!(out["status"], "done");
        assert_eq!(out["statements"][0]["message"], "0 rows changed");
        assert_eq!(out["statements"][1]["result"], shown);
        assert_eq!(out["names"], json!(["Nothing", "Answer"]));
    }

    /// Each failed statement carries its own error and position (from its
    /// receipt), and each result its own rows.
    #[test]
    fn run_file_gives_each_statement_its_own_error_and_rows() {
        let rows = json!({ "rows": 1, "tsv": "1" });
        let ran = [
            Ran { statement: Some(0), sql: "SELECT 1".into(), elapsed_ms: 1, body: "rows", rows: Some(1), affected: None, error_text: None, position: None, result: Some(rows.clone()), printed: None },
            Ran { statement: Some(1), sql: "SELECT nope".into(), elapsed_ms: 1, body: "error", rows: None, affected: None, error_text: Some("ERROR 42703: column \"nope\" does not exist".into()), position: Some(7), result: None, printed: None },
            Ran { statement: Some(2), sql: "SELEC 2".into(), elapsed_ms: 1, body: "error", rows: None, affected: None, error_text: Some("ERROR 42601: syntax error at or near \"SELEC\"".into()), position: Some(0), result: None, printed: None },
        ];
        let text = "SELECT 1;\nSELECT nope;\nSELEC 2;\n";
        let out = run_file_answer(2, false, &ran, 0, None, Some("tab-level text"), vec![], text, Engine::Postgres);
        assert_eq!(out["statements"][0]["result"], rows);
        assert_eq!(out["statements"][1]["error"]["sqlstate"], "42703");
        // 7 characters before "nope": column 8, on the file's line 2.
        assert_eq!(out["statements"][1]["error"]["position"], json!({ "line": 1, "column": 8, "exact": true, "file_line": 2 }));
        assert_eq!(out["statements"][2]["error"]["sqlstate"], "42601", "the second error too");
        assert_eq!(out["error"]["sqlstate"], "42703", "the first error on the answer");
        assert_eq!(out["failed"], 2);
        // QA Run 11: one ran, two failed: said at the top.
        assert_eq!(out["status"], "completed_with_errors");
        assert_eq!(out["message"].as_str().map(|m| m.starts_with("2 of 3 statements failed: ")), Some(true), "{}", out["message"]);
    }

    #[test]
    fn a_file_run_s_transaction_names_the_file() {
        assert_eq!(file_transaction(None, 7), json!({ "open": false }));
        let t = file_transaction(Some(json!({ "open": true, "next": "wait_transaction" })), 7);
        assert_eq!((t["file"].as_u64(), t["next_args"]["file"].as_u64()), (Some(7), Some(7)));
    }

    /// The approval card shows a file's writes ended, a PL/SQL block with
    /// its / line.
    #[test]
    fn a_file_s_writes_show_ended_on_the_card() {
        assert_eq!(super::terminated_for("UPDATE t SET a = 1", Engine::Postgres), "UPDATE t SET a = 1;");
        assert_eq!(super::terminated_for("BEGIN NULL; END;", Engine::Oracle), "BEGIN NULL; END;\n/");
        assert_eq!(super::FILE_NO_DRY_RUN, "files can't be dry-run yet");
    }

    /// edit_file's naming is read back from the file: the name there, who
    /// gave it, and a PL/SQL block counts as a statement, not a command.
    #[test]
    fn edit_file_naming_reads_the_file() {
        let text = "-- jnana: Count orders\nSELECT count(*) FROM orders;\n-- jnana: Fix notes\nBEGIN\n  UPDATE t SET a = 1 WHERE id = 1;\nEND;\n/\n-- jnana: Old name\nSELECT 2;\n";
        let sent = vec!["Count orders".to_string(), "Fix notes".to_string(), "New name".to_string()];
        let v = super::naming_from_file(text, 0..text.len(), &sent, &["Fix notes".to_string()], Engine::Oracle);
        assert_eq!(v[0], json!({ "line": 2, "name": "Count orders", "result": "written", "named_by": "agent" }));
        assert_eq!((v[1]["name"].as_str(), v[1]["result"].as_str(), v[1]["named_by"].as_str()), (Some("Fix notes"), Some("written"), Some("jnana")));
        assert_eq!((v[2]["name"].as_str(), v[2]["result"].as_str(), v[2]["sent"].as_str()), (Some("Old name"), Some("kept the name already there"), Some("New name")));
        assert!(v.as_array().unwrap().iter().all(|n| n["result"] != "kept the user's name"), "never calls the agent's own name the user's");
    }

    /// Two statements on one line keep their line: no name line splits it.
    #[test]
    fn a_shared_line_is_not_split_by_a_name() {
        assert!(super::starts_line("SELECT 1;\n  SELECT 2;", 12));
        assert!(!super::starts_line("SELECT 1; SELECT 2;", 10));
        let out = super::with_names("", 0, 0, "SELECT 1; SELECT 2;", &["One".into(), "Two".into()], Engine::Postgres);
        assert_eq!(out, "-- jnana: One\nSELECT 1; SELECT 2;");
    }

    /// expect_version refuses an edit on text that moved.
    #[test]
    fn an_edit_on_a_changed_file_is_refused() {
        let v = super::text_version("SELECT 1;");
        assert_eq!(v, super::text_version("SELECT 1;"));
        assert!(super::version_refusal(&v, &v).is_none());
        let e = super::version_refusal(&v, &super::text_version("SELECT 2;")).unwrap();
        assert_eq!(e.code, Code::BadArgs);
    }

    /// The first statement the gate asks about (the terminal card's
    /// question); and every reason a file statement could be asked about,
    /// which an agent's run sends as answered.
    #[test]
    fn a_file_stops_at_the_first_statement_jnana_asks_about() {
        assert!(super::possible_reasons("DROP TABLE x", Engine::MySql).iter().any(|r| matches!(r, jnana_db::Reason::ImplicitCommit { .. })));
        assert!(super::possible_reasons("UPDATE t SET a = 1", Engine::Postgres).iter().any(|r| matches!(r, jnana_db::Reason::UnboundedWrite { .. })));
        assert!(super::possible_reasons("UPDATE t SET a = 1 WHERE id = 2", Engine::Postgres).is_empty());
        use jnana_db::gate::{GatePrefs, GateState, Mode};
        let mode = Mode { read_only: false, confirm_commits: true, production: false };
        let prefs = GatePrefs { confirm_unbounded_writes: true };
        let idle = GateState::idle(jnana_db::Epoch::FIRST);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let file = s(&["SELECT 1", "UPDATE t SET a = 1 WHERE id = 2", "UPDATE t SET a = 1", "SELECT 2"]);
        assert_eq!(super::first_confirm(&file, Engine::Postgres, mode, prefs, idle).map(|(i, _)| i), Some(2), "no WHERE");
        let ddl = s(&["SELECT 1", "DROP TABLE x"]);
        assert_eq!(super::first_confirm(&ddl, Engine::MySql, mode, prefs, idle).map(|(i, _)| i), Some(1), "commits by itself on a confirm-commits connection");
        assert_eq!(super::first_confirm(&s(&["SELECT 1", "SELECT 2"]), Engine::Postgres, mode, prefs, idle).map(|(i, _)| i), None);
    }

    /// Esc on the file's confirmation: that statement and the rest are
    /// not_run; Run anyway leaves only the rest.
    #[test]
    fn a_declined_file_statement_and_the_rest_are_not_run() {
        // not_run's SQL, each with a why.
        let sqls = |out: &serde_json::Value| -> Vec<String> {
            let items = out["not_run"].as_array().unwrap();
            assert!(items.iter().all(|i| i["why"].is_string()), "each says why: {items:?}");
            items.iter().map(|i| i["sql"].as_str().unwrap().to_string()).collect()
        };
        let mut out = json!({ "status": "ok" });
        super::file_confirm_outcome(&mut out, 2, "DROP TABLE x", Some(super::Asked::Declined), false, vec!["SELECT 2".into()]);
        assert_eq!(out["status"], "declined");
        assert_eq!(sqls(&out), ["DROP TABLE x", "SELECT 2"]);
        assert_eq!(out["confirmation"], json!({ "statement": 2, "sql": "DROP TABLE x", "answer": "cancel", "by": "dialog" }));
        let mut out = json!({ "status": "ok" });
        super::file_confirm_outcome(&mut out, 2, "DROP TABLE x", Some(super::Asked::Confirmed), true, vec!["SELECT 2".into()]);
        assert_eq!((out["status"].as_str(), out["confirmed"].as_bool()), (Some("ok"), Some(true)));
        assert_eq!(sqls(&out), ["SELECT 2"]);
        let mut out = json!({});
        super::file_confirm_outcome(&mut out, 2, "DROP TABLE x", Some(super::Asked::Unanswered), false, vec![]);
        assert_eq!(out["status"], "no_answer");
        // The retest's contradiction: it ran with no question, so it isn't
        // not_run and isn't "not reached".
        let mut out = json!({});
        super::file_confirm_outcome(&mut out, 2, "DELETE FROM q", None, true, vec!["SELECT 3".into()]);
        assert_eq!(out["confirmation"]["answer"], "not_asked");
        assert_eq!(sqls(&out), ["SELECT 3"]);
    }

    #[test]
    fn a_scratch_saves_itself() {
        let s = save_answer(1, true, None, Some("/x/scratch.sql".into()), true);
        assert_eq!((s["scratch"].as_bool(), s["path"].as_str()), (Some(true), Some("/x/scratch.sql")));
        assert!(save_answer(1, true, None, None, false).get("note").is_none());
    }

    /// run_file headless (QueryTab::simulate): Jnana's own questions never
    /// apply to an agent's statement. The statement the tab would ask about
    /// goes alone, already answered (no dialog); the rest run in one go
    /// around it, and the file runs to its end.
    mod simulated {
        use super::super::{Asked, FileRun, Which, plan_segments, run_segments};
        use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
        use jnana_db::{Engine, Gated, Reason};
        use jnana_query::QueryTab;
        use jnana_query::test_support::{affected, failed, rows};
        use std::cell::RefCell;
        use std::rc::Rc;
        use std::sync::OnceLock;
        use std::time::Duration;

        const FILE: &str = "SELECT 1;\nSELECT 2;\nUPDATE orders SET status = 'x';\nSELECT 4;\nSELECT 5;\n";
        type Sent = Rc<RefCell<Vec<(String, Option<usize>, bool)>>>;

        fn unbounded() -> Reason {
            Reason::UnboundedWrite { verb: "UPDATE".into(), table: Some("orders".into()) }
        }

        fn statements() -> Vec<String> {
            jnana_db::sql::split_statements(FILE, Engine::Postgres)
        }

        fn file_tab(cx: &mut TestAppContext) -> (Entity<QueryTab>, VisualTestContext, Sent, gpui_kit::AnyWindowHandle) {
            file_tab_stopping(cx, None)
        }

        /// How a part of the file stops, at the statement holding the text.
        #[derive(Clone, Copy)]
        enum Stop {
            /// Jnana refuses the whole part: nothing of it is sent.
            Refuse(&'static str),
            /// The server fails that statement; the part stops there.
            Fail(&'static str),
        }

        /// The app with one Postgres connection in its store, not connected
        /// yet; its id.
        fn app_with_profile(cx: &mut TestAppContext) -> uuid::Uuid {
            static CONFIG: OnceLock<std::path::PathBuf> = OnceLock::new();
            CONFIG.get_or_init(|| {
                let dir = std::env::temp_dir().join(format!("jnana-app-run-file-{}", std::process::id()));
                let _ = std::fs::create_dir_all(&dir);
                // SAFETY: set once, before this test's App reads them.
                unsafe {
                    std::env::set_var("JNANA_CONFIG_DIR", &dir);
                    std::env::set_var("JNANA_NO_KEYCHAIN", "1");
                    std::env::set_var("JNANA_NO_DISCOVERY", "1");
                }
                dir
            });
            let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
            let id = profile.id;
            cx.update(|cx| {
                gpui_kit::init(cx);
                jnana_ui::init(cx);
                jnana_connections::init(cx);
                jnana_scripts::init(cx);
                jnana_query::txn::Transactions::ensure(cx);
                jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx));
            });
            cx.run_until_parked();
            id
        }

        /// A window holding a file tab of [`FILE`] on connection `id`.
        fn open_file_tab(cx: &mut TestAppContext, id: uuid::Uuid) -> (Entity<QueryTab>, VisualTestContext, gpui_kit::AnyWindowHandle) {
            let (handle, tab) = cx
                .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(Some(id), FILE.into(), false, window, cx))))
                .expect("open the test window");
            let window: gpui_kit::AnyWindowHandle = handle.into();
            (tab, VisualTestContext::from_window(window, cx), window)
        }

        /// [`file_tab`], with one part stopping as `stop` says.
        fn file_tab_stopping(cx: &mut TestAppContext, stop: Option<Stop>) -> (Entity<QueryTab>, VisualTestContext, Sent, gpui_kit::AnyWindowHandle) {
            let id = app_with_profile(cx);
            cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
            cx.run_until_parked();
            let (tab, mut vcx, window) = open_file_tab(cx, id);
            let sent: Sent = Rc::default();
            let log = sent.clone();
            tab.update(&mut vcx, |t, _| {
                t.simulate(Rc::new(move |script: &str, statement: Option<usize>, confirmed: bool| {
                    if let Some(Stop::Refuse(word)) = stop.filter(|s| matches!(s, Stop::Refuse(w) if script.contains(*w))) {
                        return Some(Gated::Refused(jnana_db::Refusal {
                            reason: jnana_db::RefuseReason::OutsideTransaction { verb: word.into() },
                            statement: word.into(),
                            message: format!("{word} can’t run inside a transaction, so it was not run."),
                        }));
                    }
                    log.borrow_mut().push((script.to_string(), statement, confirmed));
                    if script.contains("UPDATE") && !confirmed {
                        return Some(Gated::confirm_for_test(vec![unbounded()], 7));
                    }
                    let mut events = Vec::new();
                    for (i, s) in jnana_db::sql::split_statements(script, Engine::Postgres).iter().enumerate() {
                        let sql = s.trim().trim_end_matches(';').trim();
                        if let Some(Stop::Fail(word)) = stop
                            && sql.contains(word)
                        {
                            // The server stops the part at its error.
                            events.extend(failed(i, sql, "relation \"nope\" does not exist"));
                            break;
                        }
                        if sql.starts_with("UPDATE") {
                            events.extend(affected(i, sql, 9));
                        } else {
                            events.extend(rows(i, sql, &[("?column?", "int4")], &[&[Some("1")]], false));
                        }
                    }
                    Some(Gated::Ran(events))
                }))
            });
            vcx.run_until_parked();
            (tab, vcx, sent, window)
        }

        /// Starts run_file's segments for the whole file, as run_file does.
        type Done = Rc<RefCell<Option<FileRun>>>;

        fn start(tab: &Entity<QueryTab>, window: gpui_kit::AnyWindowHandle, vcx: &mut VisualTestContext) -> Done {
            start_waiting(tab, window, vcx, Duration::from_secs(20))
        }

        /// [`start`] with its own wait_ms (run_once measures it in real time).
        fn start_waiting(tab: &Entity<QueryTab>, window: gpui_kit::AnyWindowHandle, vcx: &mut VisualTestContext, wait: Duration) -> Done {
            let segments = plan_segments(None, &statements(), Engine::Postgres);
            let file = tab.clone();
            let done: Done = Rc::default();
            let out = done.clone();
            vcx.spawn(move |mut cx: gpui_kit::AsyncApp| async move {
                let all = run_segments(&file, segments, &statements(), Some("r1".into()), "f1", "Fix the totals", wait, window, &mut cx)
                    .await
                    .expect("the window is open");
                *out.borrow_mut() = Some(all);
            })
            .detach();
            done
        }

        /// The run's answer, once run_file's segments ended.
        fn finished(vcx: &mut VisualTestContext, done: &Done) -> FileRun {
            pump(vcx, |_| done.borrow().is_some());
            done.borrow_mut().take().expect("finished")
        }

        /// Lets the run's polling go on until `done`.
        fn pump(vcx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
            for _ in 0..100 {
                if done(vcx) {
                    return;
                }
                vcx.executor().advance_clock(Duration::from_millis(100));
                vcx.run_until_parked();
            }
            panic!("the run didn't get there");
        }

        /// The statement the tab could ask about goes alone with every
        /// reason it could ask already answered; the rest around it in one
        /// go; a file with none runs as a script.
        #[test]
        fn the_plan_sends_the_asked_statement_answered_and_runs_to_the_end() {
            let plan = plan_segments(None, &statements(), Engine::Postgres);
            assert!(matches!(plan.as_slice(), [Which::Range(1, 2), Which::Answered(3, _), Which::Range(4, 5)]), "{plan:?}");
            let Which::Answered(_, reasons) = &plan[1] else { unreachable!() };
            assert!(reasons.contains(&unbounded()), "{reasons:?}");
            let reads = jnana_db::sql::split_statements("SELECT 1;\nSELECT 2;\n", Engine::Postgres);
            assert!(matches!(plan_segments(None, &reads, Engine::Postgres).as_slice(), [Which::Script]));
            assert!(matches!(plan_segments(Some(4), &statements(), Engine::Postgres).as_slice(), [Which::One(4)]));
            assert!(matches!(plan_segments(Some(3), &statements(), Engine::Postgres).as_slice(), [Which::Answered(3, _)]));
            // First and last statements asked about: no empty ranges.
            let edges = jnana_db::sql::split_statements("DELETE FROM a;\nSELECT 1;\nUPDATE b SET c = 1;\n", Engine::Postgres);
            assert!(matches!(plan_segments(None, &edges, Engine::Postgres).as_slice(), [Which::Answered(1, _), Which::One(2) | Which::Range(2, 2), Which::Answered(3, _)]));
        }

        /// An agent's file run: no question opens (Jnana's questions never
        /// apply to an agent's statement), the UPDATE is sent answered, and
        /// the statements after it run too.
        #[gpui_kit::test]
        fn an_agents_file_run_asks_nothing_and_runs_to_the_end(cx: &mut TestAppContext) {
            let (tab, mut vcx, sent, window) = file_tab(cx);
            let run = start(&tab, window, &mut vcx);
            let all = finished(&mut vcx, &run);
            assert!(tab.read_with(&vcx, |t, _| t.confirming().is_none()), "no dialog");
            assert!(vcx.update(|_, cx| !super::super::super::prompts::request_waits("r1", cx)), "never blocked for a question");
            assert_eq!(all.dialog, None);
            assert_eq!(all.unsent, None);
            assert!(!matches!(all.asked, Some(Asked::Confirmed | Asked::Declined | Asked::Unanswered)), "{:?}", all.asked);
            let sent = sent.borrow().clone();
            assert!(sent.iter().any(|s| s.0.contains("UPDATE") && s.2), "the UPDATE went answered: {sent:?}");
            assert!(sent.iter().any(|s| s.0.contains("SELECT 4") && s.0.contains("SELECT 5") && !s.0.contains("UPDATE")), "the rest ran: {sent:?}");
            assert_eq!(all.ran.iter().map(|r| r.statement).collect::<Vec<_>>(), [Some(0), Some(1), Some(2), Some(3), Some(4)], "each statement once, to the end");
            assert_eq!(all.ran[2].affected, Some(9));
        }

        /// Phase 23: Jnana refusing a part of the file partway (nothing of
        /// it sent) stops the run there, and the agent is told what didn't
        /// run from that part's first statement, not from the part after
        /// it (there is none here, so the old answer listed nothing).
        #[gpui_kit::test]
        fn a_refusal_partway_lists_its_part_as_not_run(cx: &mut TestAppContext) {
            let (tab, mut vcx, sent, window) = file_tab_stopping(cx, Some(Stop::Refuse("SELECT 4")));
            let run = start(&tab, window, &mut vcx);
            let all = finished(&mut vcx, &run);
            assert!(all.error_text.is_some(), "the refusal is the run's error");
            assert_eq!(all.unsent, Some(4), "listed from the refused part's first statement");
            assert_eq!(all.ran.iter().map(|r| r.statement).collect::<Vec<_>>(), [Some(0), Some(1), Some(2)], "what ran before it, and nothing after");
            assert!(!sent.borrow().iter().any(|s| s.0.contains("SELECT 4") || s.0.contains("SELECT 5")), "nothing of the refused part was sent");
            let agent = agent_side(&tab, &mut vcx, &all);
            assert_eq!(agent.first().map(|v| v["why"].clone()), Some(serde_json::json!(super::super::REFUSED_WHY)), "the refused one says so");
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![5], vec![5]));
        }

        /// A run that stopped with no evidence of any specific cause (no
        /// error, no refusal, no connect failure, no confirmation): both
        /// sides say only that it was stopped, never "refused" or "failed"
        /// for something that didn't happen.
        #[gpui_kit::test]
        fn a_stop_with_no_known_cause_is_told_as_stopped_both_ways(cx: &mut TestAppContext) {
            let (tab, mut vcx, _sent, _window) = file_tab(cx);
            let ran = |ix: usize| super::super::Ran {
                statement: Some(ix),
                sql: String::new(),
                elapsed_ms: 0,
                body: "rows",
                rows: None,
                affected: None,
                error_text: None,
                position: None,
                result: None,
                printed: None,
            };
            // Statements 1 and 2 ran; the run stopped before 3.
            let all = FileRun { unsent: Some(3), ran: vec![ran(0), ran(1)], ..FileRun::default() };
            assert_eq!(super::super::unsent_cause(&all, &[]), jnana_query::Unsent::Stopped);
            let agent = agent_side(&tab, &mut vcx, &all);
            assert!(agent.iter().all(|v| v["why"] == serde_json::json!("not sent: the file run was stopped before its turn")), "{agent:?}");
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![3, 4, 5], vec![3, 4, 5]));
        }

        /// What didn't run, as each side says it: the statement numbers
        /// (1-based) of the agent's `not_run`, and of the tab's "Not run"
        /// rows in its Activity, both in order.
        ///
        /// One difference is by design and left out here: a **refused**
        /// statement is in the agent's `not_run` (with its own why), while
        /// the panel gives it the refusal's own row ("Not sent", the
        /// refusal's words), not a "Not run" row. Both account for it; the
        /// refusal row is asserted on its own where it is built.
        ///
        /// It first does what run_file does after its parts: lists in the
        /// tab what it never sent (these tests drive `run_segments` alone).
        fn the_two_accounts(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, all: &FileRun) -> (Vec<usize>, Vec<usize>) {
            let file = tab.clone();
            vcx.update(|_, cx| super::super::list_unsent_in_tab(&file, &statements(), all, cx));
            vcx.run_until_parked();
            let told = agent_side(tab, vcx, all);
            let agent: Vec<usize> = told
                .iter()
                .filter(|v| v["why"] != serde_json::json!(super::super::REFUSED_WHY))
                .filter_map(|v| v["statement"].as_u64().map(|n| n as usize))
                .collect();
            // By the rows' keys, not their words: the words differ by why
            // (a stop, or the agent no longer waiting), the statements not.
            let panel = tab.read_with(vcx, |t, _| t.not_run_numbers_for_test());
            // And each statement's reason, the same on both sides (QA run
            // 24: the panel said "stopped" where the agent was told
            // "failed" or "couldn't connect"). By value: the cause the
            // agent's answer was built from, and the cause whose sentence
            // each panel row carries (the words are the user's, and change).
            use jnana_query::Unsent;
            let notes = tab.read_with(vcx, |t, _| t.not_sent_notes());
            let running = all.ran.iter().find(|r| r.body == "pending").and_then(|r| r.statement).unwrap_or(all.unsent.unwrap_or(2).saturating_sub(2));
            let told_cause = if all.timed_out { Unsent::StoppedWaiting { running } } else { super::super::unsent_cause(all, &notes) };
            let causes = [Unsent::Failed, Unsent::Refused, Unsent::Confirmation, Unsent::Connect, Unsent::Stopped, Unsent::StoppedWaiting { running }];
            for n in notes.iter().filter(|n| n.key.starts_with("not-run-")) {
                let shown = causes.iter().copied().find(|u| u.sentence() == n.sentence);
                assert_eq!(shown, Some(told_cause), "{}: the panel's reason is the agent's ({:?})", n.key, n.sentence);
            }
            (agent, panel)
        }

        /// The agent's `not_run`, as run_file builds it: its cause from the
        /// tab's own rows, as the panel's.
        fn agent_side(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, all: &FileRun) -> Vec<serde_json::Value> {
            let notes = tab.read_with(vcx, |t, _| t.not_sent_notes());
            super::super::unsent_json(&statements(), all, super::super::unsent_cause(all, &notes))
        }

        /// QA run 24: a code run whose code returned while a statement it
        /// started in a file tab still runs. Its head never says
        /// "Completed" while there is something to watch; once the
        /// statement ends, it does.
        #[gpui_kit::test]
        fn a_code_runs_head_waits_for_the_statements_it_started(cx: &mut TestAppContext) {
            use crate::agent_log::State;
            use crate::agents::code;
            let (tab, mut vcx, _sent, _window) = file_tab(cx);
            tab.update(&mut vcx, |t, cx| t.set_between_statements_for_test(Some("RaviBot"), cx));
            let file = tab.clone();
            vcx.update(|_, cx| {
                code::add_run_for_test(424, uuid::Uuid::new_v4(), "RaviBot", "Fix the totals", &[1], Some("completed"), cx);
                code::code_returned_while_running_for_test(424, &file, cx);
            });
            let head = |vcx: &mut VisualTestContext| vcx.update(|_, cx| code::run_by_label("c424", cx).expect("the run"));
            let h = head(&mut vcx);
            assert!(matches!(h.state, State::Running(_)), "still something to watch, never Completed: {:?}", h.also);
            assert!(h.also.as_deref().is_some_and(|a| a.starts_with("code finished · statements still running in")), "{:?}", h.also);
            assert_eq!(h.tone, jnana_ui::Tone::Agent);
            // The statement ends: now the head says how the code ended.
            tab.update(&mut vcx, |t, cx| t.cancel_by(jnana_db::CancelledBy::User, cx));
            vcx.run_until_parked();
            let h = head(&mut vcx);
            assert!(matches!(h.state, State::Completed), "the statements ended: Completed now");
        }

        /// wait_ms ending **inside** a part (QA run 24: `select 1; select
        /// pg_sleep(14); select 3; select 4`, one part): the part goes on,
        /// so 3 and 4 still run. Neither side lists them as not run (they
        /// aren't), and the agent is told they're still to run, each
        /// saying it runs when the slow one finishes.
        #[gpui_kit::test]
        fn a_wait_that_ended_inside_a_part_lists_nothing_as_not_run(cx: &mut TestAppContext) {
            let (tab, mut vcx, _sent, _window) = file_tab(cx);
            let ran = |ix: usize, body: &'static str| super::super::Ran {
                statement: Some(ix),
                sql: String::new(),
                elapsed_ms: 0,
                body,
                rows: None,
                affected: None,
                error_text: None,
                position: None,
                result: None,
                printed: None,
            };
            // Statement 1 done, 2 still running, the part runs to 4.
            let all = FileRun { timed_out: true, part_end: Some(4), ran: vec![ran(0, "rows"), ran(1, "pending")], ..FileRun::default() };
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![], vec![]), "nothing is not run: the part continues");
            let queued = super::super::still_to_run(&statements(), &all);
            assert_eq!(queued.iter().map(|q| q["statement"].as_u64().unwrap()).collect::<Vec<_>>(), [3, 4]);
            for q in &queued {
                assert_eq!(q["status"], "queued");
                assert!(q["message"].as_str().unwrap().contains("runs when statement 2 finishes"), "{q}");
            }
        }

        /// wait_ms ending: the part running goes on, so nothing of it is
        /// listed; the parts after it were never sent, and both sides name
        /// them. Staged from the FileRun run_file sees (a simulated run
        /// ends at once, so it can't outlast wait_ms): statement 3 still
        /// running, the part from 4 never sent.
        #[gpui_kit::test]
        fn the_parts_after_a_wait_that_ended_are_told_the_same_both_ways(cx: &mut TestAppContext) {
            let (tab, mut vcx, _sent, _window) = file_tab(cx);
            let all = FileRun { timed_out: true, unsent: Some(4), ..FileRun::default() };
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![4, 5], vec![4, 5]));
        }

        /// The server failing a statement partway through a part: the rest
        /// of that part never reached it, and both sides name the same
        /// statements (the failed one ran, so neither lists it).
        #[gpui_kit::test]
        fn a_failure_inside_the_last_part_is_told_the_same_both_ways(cx: &mut TestAppContext) {
            let (tab, mut vcx, _sent, window) = file_tab_stopping(cx, Some(Stop::Fail("SELECT 4")));
            let run = start(&tab, window, &mut vcx);
            let all = finished(&mut vcx, &run);
            assert!(all.error_text.is_some(), "the failure is the run's error");
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![5], vec![5]));
        }

        /// A failure in the **first** part: run_file then never sends the
        /// parts after it (the answered UPDATE and the last two SELECTs),
        /// so they too did not run, and both sides name 2 to 5. The tab's
        /// own rows cover only the part it was running (the later parts were
        /// never a run of the tab's), so run_file lists the rest in the same
        /// rows (`list_unsent_in_tab`). Before that the panel named only 2:
        /// the user was never told 3 to 5 didn't run (the coordinator's
        /// ruling: the panel was the side giving a short account).
        #[gpui_kit::test]
        fn a_failure_before_later_parts_is_told_the_same_both_ways(cx: &mut TestAppContext) {
            let (tab, mut vcx, sent, window) = file_tab_stopping(cx, Some(Stop::Fail("SELECT 1")));
            let run = start(&tab, window, &mut vcx);
            let all = finished(&mut vcx, &run);
            assert!(!sent.borrow().iter().any(|s| s.0.contains("UPDATE")), "the later parts were never sent");
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![2, 3, 4, 5], vec![2, 3, 4, 5]));
        }

        /// QA run 24d: Jnana couldn't connect, so nothing of the file was
        /// sent. Through the real path (no simulated runs): the tab waits on
        /// the connect, the connect fails, the tab shows its connect row.
        /// The agent is told every statement, 1 to 5, as not run because
        /// Jnana couldn't connect. The panel's connect row stands for
        /// statement 1 (it carries its SQL), and statements 2 to 5 each get a
        /// "Not run" row with the same cause. Before the fix the panel had
        /// the connect row alone: `list_unsent_in_tab` assumed the first
        /// statement not run is never statement 1.
        #[gpui_kit::test]
        fn a_connect_failure_is_told_the_same_both_ways(cx: &mut TestAppContext) {
            let (tab, mut vcx, id, run) = connecting_file_run(cx, Duration::from_secs(20));
            // Seen waiting for the connection, then the connect fails.
            assert!(pump_real(&mut vcx, Duration::from_millis(300), &run).is_none(), "the part waits for its connection: not ended");
            fail_connect(&mut vcx, id);
            let all = pump_real(&mut vcx, Duration::from_secs(5), &run).expect("the run ended once the connect failed");
            assert_connect_failure_account(&tab, &mut vcx, &all);
        }

        /// The bug the line above fixed (found writing it): a connect slower
        /// than run_once's 2 s "never started" rule ended the part with
        /// nothing said, and the next part was sent behind it. Now a run
        /// waiting for its connection counts as running: the connect
        /// failing after 2.2 s still gives the connect-failure account.
        /// Costs 2.2 s of real time (run_once's rule is real time).
        #[gpui_kit::test]
        fn a_connect_that_fails_after_two_seconds_is_still_a_connect_failure(cx: &mut TestAppContext) {
            let (tab, mut vcx, id, run) = connecting_file_run(cx, Duration::from_secs(20));
            assert!(
                pump_real(&mut vcx, Duration::from_millis(2200), &run).is_none(),
                "still waiting past 2 s: the part never ended by itself, and nothing after it was sent"
            );
            fail_connect(&mut vcx, id);
            let all = pump_real(&mut vcx, Duration::from_secs(5), &run).expect("the run ended once the connect failed");
            assert_connect_failure_account(&tab, &mut vcx, &all);
        }

        /// wait_ms ending while the connect is still in flight: nothing
        /// started and nothing after the waiting part is sent. The agent is
        /// told so (status waiting_for_connection, the part's statements
        /// each "Not started", never "running"); the parts after it are in
        /// not_run, and the panel lists the same ones as the agent having
        /// stopped waiting.
        #[gpui_kit::test]
        fn a_connect_slower_than_wait_ms_is_told_as_waiting_for_the_connection(cx: &mut TestAppContext) {
            let (tab, mut vcx, _id, run) = connecting_file_run(cx, Duration::from_millis(400));
            let all = pump_real(&mut vcx, Duration::from_secs(5), &run).expect("wait_ms ended");
            assert!(all.timed_out);
            assert_eq!(all.connecting, Some((1, 2)), "the first part (1 to 2) waits for the connection");
            assert!(all.ran.is_empty() && all.error_text.is_none(), "nothing started, nothing failed");
            assert_eq!(all.unsent, Some(3), "the parts after it were never sent: run_segments stopped there");
            assert!(tab.read_with(&vcx, |t, _| t.is_waiting_for_connection() && !t.is_running()), "the tab still waits; nothing runs");

            let agent = agent_side(&tab, &mut vcx, &all);
            assert!(agent.iter().all(|v| v["why"] == serde_json::json!(super::super::CONNECTING_AFTER_WHY)), "{agent:?}");
            let mut out = serde_json::json!({ "statements": [], "not_run": agent });
            super::super::connecting_answer(&mut out, &statements(), &all, 1, 2);
            assert_eq!(out["status"], "waiting_for_connection");
            assert_eq!(out["running"], false, "never “running”");
            assert_eq!(out["nothing_sent"], true);
            let waiting: Vec<_> = out["statements"].as_array().unwrap().iter().map(|s| (s["statement"].as_u64().unwrap(), s["status"].as_str().unwrap().to_string())).collect();
            assert_eq!(waiting, [(1, "waiting_for_connection".to_string()), (2, "waiting_for_connection".to_string())]);
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![3, 4, 5], vec![3, 4, 5]));
        }

        /// The user stops (Esc) a file run that waits for its connection:
        /// nothing of it was sent, and nothing after it is (before, the next
        /// part was sent behind the stop: the held part ended with no error,
        /// so run_segments went on). Both sides say "stopped", never
        /// anything that implies a statement reached the server.
        #[gpui_kit::test]
        fn a_run_stopped_while_it_waits_for_its_connection_sends_nothing_after(cx: &mut TestAppContext) {
            let (tab, mut vcx, _id, run) = connecting_file_run(cx, Duration::from_secs(20));
            assert!(pump_real(&mut vcx, Duration::from_millis(300), &run).is_none(), "waiting for its connection");
            tab.update(&mut vcx, |t, cx| t.cancel_by(jnana_db::CancelledBy::User, cx));
            vcx.run_until_parked();
            let all = pump_real(&mut vcx, Duration::from_secs(5), &run).expect("the run ended at the stop");
            assert!(!all.timed_out && all.connecting.is_none() && all.error_text.is_none());
            assert!(all.ran.is_empty(), "nothing ran");
            assert_eq!(all.unsent, Some(1), "nothing of the file was sent, the first part included");
            assert!(tab.read_with(&vcx, |t, _| !t.is_waiting_for_connection() && !t.is_running()), "and nothing started after the stop");
            let notes = tab.read_with(&vcx, |t, _| t.not_sent_notes());
            assert_eq!(super::super::unsent_cause(&all, &notes), jnana_query::Unsent::Stopped);
            // Statement 1 is the user's own stop (the tab writes no row for
            // it); 2 to 5 each have a row.
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![1, 2, 3, 4, 5], vec![2, 3, 4, 5]));
        }

        /// A file tab on a connection that is connecting (a connect in
        /// flight that never answers by itself), with run_file's parts
        /// started on it: the real path, no simulated runs.
        fn connecting_file_run(cx: &mut TestAppContext, wait: Duration) -> (Entity<QueryTab>, VisualTestContext, uuid::Uuid, Done) {
            let id = app_with_profile(cx);
            cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.connecting_for_test(id, cx)));
            cx.run_until_parked();
            let (tab, mut vcx, window) = open_file_tab(cx, id);
            let run = start_waiting(&tab, window, &mut vcx, wait);
            vcx.run_until_parked();
            (tab, vcx, id, run)
        }

        fn fail_connect(vcx: &mut VisualTestContext, id: uuid::Uuid) {
            vcx.update(|_, cx| {
                jnana_connections::ConnectionRegistry::global(cx)
                    .update(cx, |c, cx| c.fail_for_test(id, "connection refused (os error 61)", std::time::SystemTime::now(), cx))
            });
            vcx.run_until_parked();
        }

        /// Lets `real` of real time pass (run_once measures wait_ms and its
        /// 2 s rule with `Instant`), the test clock with it, or less if the
        /// run ends first; the run's result, if it ended.
        fn pump_real(vcx: &mut VisualTestContext, real: Duration, run: &Done) -> Option<FileRun> {
            let until = std::time::Instant::now() + real;
            while std::time::Instant::now() < until && run.borrow().is_none() {
                std::thread::sleep(Duration::from_millis(20));
                vcx.executor().advance_clock(Duration::from_millis(100));
                vcx.run_until_parked();
            }
            run.borrow_mut().take()
        }

        /// The connect-failure account both ways: nothing ran, the
        /// driver's words are the error, the agent is told 1 to 5 and the
        /// panel's connect row stands for 1 with rows for 2 to 5.
        fn assert_connect_failure_account(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, all: &FileRun) {
            assert!(all.connecting.is_none() && !all.timed_out, "ended by the failure, not by wait_ms");
            assert!(all.ran.is_empty(), "nothing ran: {:?}", all.ran.iter().map(|r| r.statement).collect::<Vec<_>>());
            assert!(all.error_text.as_deref().is_some_and(|e| e.contains("connection refused")), "the driver's words are the run's error: {:?}", all.error_text);
            assert_eq!(all.unsent, Some(1), "listed from statement 1");

            let notes = tab.read_with(vcx, |t, _| t.not_sent_notes());
            assert_eq!(super::super::unsent_cause(all, &notes), jnana_query::Unsent::Connect, "the cause, from the tab's connect row: {notes:?}");
            let agent = agent_side(tab, vcx, all);
            assert!(agent.iter().all(|v| v["why"] == serde_json::json!(super::super::CONNECT_WHY)), "each told Jnana couldn't connect: {agent:?}");
            // The two accounts differ by one row, by design: the agent's
            // statement 1 is the panel's connect row.
            assert_eq!(the_two_accounts(tab, vcx, all), (vec![1, 2, 3, 4, 5], vec![2, 3, 4, 5]));
            let notes = tab.read_with(vcx, |t, _| t.not_sent_notes());
            let connect = notes.iter().find(|n| n.key == "connect").unwrap_or_else(|| panic!("the connect row: {notes:?}"));
            assert!(!connect.not_run, "it stands for statement 1, not a Not run row of its own");
        }

        // Not compared here, and why:
        // - A held COMMIT: run_file's `not_run` for it is built from
        //   `HeldCommit` (the COMMIT and the `rest` after it); the tab's
        //   rows come from its own `tell_held_commit`. Staging it needs a
        //   Confirm-commits connection with an open transaction, which this
        //   simulator does not do, so the two are not yet compared: a gap,
        //   not a proof that they agree.
        // - A declined confirmation: an agent's file run never meets the
        //   tab's own confirmation (every statement goes answered, see
        //   `an_agents_file_run_asks_nothing_and_runs_to_the_end`); a
        //   denied write card runs nothing at all, before the tab runs, so
        //   the panel has no run to list and `not_run` lists every
        //   statement (file_stopped). The card says what was denied.
        // (wait_ms ending is compared above, from a staged FileRun.)
    }
}
