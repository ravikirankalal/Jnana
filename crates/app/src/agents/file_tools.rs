//! The agent and the user in one file (phase 9b, docs/PHASE9.md, boards
//! "The agent opens a file" and "Editing a file together"): `open_file`
//! opens (or creates) a `.sql` file in the connection's Jnana folder, in a
//! query tab in front with the agent's strip; `read_file` reads any file on
//! a connection in agent mode, unsaved text included; `edit_file` replaces
//! lines through the editor (one ⌘Z undoes it, the user's cursor stays);
//! `save_file` saves; `run_file` runs the file or one statement as the
//! user's ⌘⇧↵ would, so it needs read and write access. Each is a step.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_db::AgentAccess;
use jnana_query::{QueryTab, SaveOutcome, TextFormat, Tone};
use jnana_terminal::RunBy;
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::tools::{Res, own_terminal, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentState, AgentSteps, Entry};

pub const TOOLS: [&str; 5] = ["open_file", "read_file", "edit_file", "save_file", "run_file"];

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
        _ => return None,
    })
}

fn window_gone(e: impl std::fmt::Display) -> String {
    format!("Jnana's window is gone: {e}")
}

fn json_err(code: &str, message: &str) -> String {
    json!({ "code": code, "message": message }).to_string()
}

/// `name` inside `folder`: relative, no `..`, ending in `.sql`. An absolute
/// path is taken only inside the folder.
fn file_in(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let given = Path::new(name);
    let rel = if given.is_absolute() {
        given.strip_prefix(folder).map_err(|_| format!("{name} is outside the connection's Jnana folder ({}); give a name inside it", folder.display()))?
    } else {
        given
    };
    if rel.as_os_str().is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("\"{name}\" isn't a file name inside the Jnana folder"));
    }
    let mut path = folder.join(rel);
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("sql")) {
        path.as_mut_os_string().push(".sql");
    }
    Ok(path)
}

/// `args["file"]` as an id, a path or a title, among `tabs`; the last of
/// `tabs` when absent.
fn pick(tabs: Vec<Entity<QueryTab>>, args: &Value, cx: &gpui_kit::App) -> Option<Entity<QueryTab>> {
    let key = match args.get("file") {
        None | Some(Value::Null) => return tabs.last().cloned(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return None,
    };
    tabs.into_iter().find(|q| {
        let tab = q.read(cx);
        q.entity_id().as_u64().to_string() == key
            || tab.file_path().is_some_and(|p| p.to_string_lossy() == key || p.file_name().is_some_and(|n| n.to_string_lossy() == key))
            || tab.title().as_ref() == key
    })
}

/// A file the agent opened (it may edit, save and run those).
fn own_file(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, String> {
    cx.update(|cx| {
        let mine = Hub::global(cx).read(cx).files(client);
        if mine.is_empty() {
            return Err("you have no file open; call open_file first".to_string());
        }
        pick(mine, args, cx).ok_or_else(|| "no file of yours by that id, path or title; open_file opens one (the user's too)".to_string())
    })
}

/// A file the agent may read: its own, or any on a connection in agent mode.
pub(super) fn readable_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, String> {
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or("Jnana's window is still opening; try again")?;
    cx.update(|cx| {
        let mut tabs = ws.read(cx).shared_files(cx);
        // The agent's own last, so they win without a "file".
        let mine = Hub::global(cx).read(cx).files(client);
        tabs.retain(|q| !mine.contains(q));
        tabs.extend(mine);
        pick(tabs, args, cx).ok_or_else(|| "no file you may read by that id, path or title: yours, or one open on a connection in agent mode".to_string())
    })
}

/// Brings the file's tab to the front: the agent never works out of sight.
pub(super) fn show(file: &Entity<QueryTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), String> {
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or("Jnana's window is still opening; try again")?;
    cx.update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.show_agent_file(file, window, cx))).map_err(window_gone)
}

/// A step about a file: its number and Activity entry, and the file's strip
/// names it.
pub(super) fn begin_step(client: ClientId, file: &Entity<QueryTab>, title: &str, reason: &str, strip: &str, state: AgentState, cx: &mut AsyncApp) -> Result<(u32, usize), String> {
    cx.update(|cx| {
        let connection = file.read(cx).connection(cx).ok_or("the file's connection is gone")?;
        let agent = Hub::global(cx).read(cx).client_name(client).ok_or("you were disconnected")?;
        let (step, ix) = AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(connection, &agent, cx);
            let step = s.next_step(connection);
            let entry = Entry { step: Some(step), by: RunBy::Agent, title: title.to_string(), reason: reason.to_string(), tab: None, block: None, file: Some(file.downgrade()), outcome: None };
            let ix = s.push(connection, entry, cx);
            s.set_state(connection, state, cx);
            (step, ix)
        });
        file.update(cx, |f, cx| f.set_agent_strip(Some((&agent, Some(step), strip)), cx));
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

/// Back to the resting strip once the step is done.
pub(super) fn calm_strip(client: ClientId, file: &Entity<QueryTab>, step: u32, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(agent) = Hub::global(cx).read(cx).client_name(client) else { return };
        file.update(cx, |f, cx| f.set_agent_strip(Some((&agent, Some(step), "is working in this file with you. Its edits are undone with ⌘Z.")), cx));
    });
}

pub(super) fn name_of(file: &Entity<QueryTab>, cx: &gpui_kit::App) -> String {
    let tab = file.read(cx);
    tab.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tab.title().to_string())
}

fn file_json(file: &Entity<QueryTab>, cx: &gpui_kit::App) -> Value {
    let tab = file.read(cx);
    json!({
        "file": file.entity_id().as_u64(),
        "path": tab.file_path().map(|p| p.display().to_string()),
        "title": tab.title().to_string(),
        "unsaved": tab.is_unsaved(cx),
        "lines": tab.sql(cx).lines().count(),
        "statements": tab.statement_count(),
        "text": tab.numbered_text(cx),
    })
}

/// Opens (or creates, with `text`) a file in the connection's Jnana folder.
fn open_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    if args.get("file").is_some_and(|f| !f.is_null()) && str_arg(args, "path").is_none() {
        return adopt_file(client, args, t, cx);
    }
    let name = str_arg(args, "path").ok_or("\"path\" is required: a file name in the connection's Jnana folder, like fixes/orders.sql")?.to_string();
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let terminal = cx.update(|cx| own_terminal(client, args, cx))?;
    let connection: Uuid = cx.update(|cx| terminal.read(cx).connection());
    let folder = cx.update(|cx| crate::scripts::jnana_folder(connection, cx));
    let path = file_in(&folder, &name)?;
    let created = !path.exists();
    if created {
        let text = args.get("text").and_then(Value::as_str).unwrap_or("");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("couldn't create {}: {e}", path.display()))?;
    }
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or("Jnana's window is still opening; try again")?;
    let file = cx
        .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, &path, window, cx)))
        .map_err(window_gone)?
        .ok_or("the file didn't open (its connection is gone)")?;
    cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.add_file(client, &file)));
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (title, strip) = if created {
        (format!("Created {file_name}"), "created this file. You can type in it too; its edits are undone with ⌘Z.")
    } else {
        (format!("Opened {file_name}"), "is working in this file with you. Its edits are undone with ⌘Z.")
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, strip, AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    // The file reads in a moment; its text is in the tab once loaded.
    let mut out = cx.update(|cx| file_json(&file, cx));
    out["step"] = json!(step);
    out["created"] = json!(created);
    Ok(out)
}

/// An open tab (a file, a scratch or a table tab) on a connection in agent
/// mode becomes one the agent works in: in front, with its strip.
fn adopt_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = readable_file(client, args, t, cx)?;
    show(&file, t, cx)?;
    cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.add_file(client, &file)));
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&file, cx));
    let (step, ix) = begin_step(client, &file, &format!("Opened {name}"), &reason, "is working in this tab with you. Its edits are undone with ⌘Z.", AgentState::Idle, cx)?;
    finish(&file, ix, None, cx);
    let mut out = cx.update(|cx| file_json(&file, cx));
    out["step"] = json!(step);
    Ok(out)
}

fn read_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = readable_file(client, args, t, cx)?;
    let mine = cx.update(|cx| Hub::global(cx).read(cx).files(client).contains(&file));
    let mut out = cx.update(|cx| file_json(&file, cx));
    out["yours"] = json!(mine);
    Ok(out)
}

/// Replaces lines `start_line..=end_line` with `text` (insert: end_line =
/// start_line - 1).
async fn edit_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    let start = args.get("start_line").and_then(Value::as_u64).ok_or("\"start_line\" is required (1-based)")? as usize;
    let end = args.get("end_line").and_then(Value::as_u64).map_or(start, |e| e as usize);
    let text = args.get("text").and_then(Value::as_str).ok_or("\"text\" is required: the new lines (empty deletes them)")?.to_string();
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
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
            return Err(e);
        }
    };
    finish(&file, ix, Some(format!("−{} +{}", edit.removed, edit.added)), cx);
    calm_strip(client, &file, step, cx);
    let mut out = cx.update(|cx| file_json(&file, cx));
    out["step"] = json!(step);
    out["removed"] = json!(edit.removed);
    out["added"] = json!(edit.added);
    Ok(out)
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
    Ok(json!({ "step": step, "saved": saved, "error": error }))
}

/// Runs the file (or statement `statement`, 1-based) in its tab, like
/// ⌘⇧↵; read and write access only.
async fn run_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    let reason = str_arg(args, "reason").ok_or("\"reason\" is required: one sentence the user reads in Activity")?.to_string();
    let access = cx.update(|cx| {
        let connection = file.read(cx).connection(cx)?;
        let profile = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?.clone();
        Some((AppPrefs::global(cx).prefs().agents.access_to(&profile), profile.engine))
    });
    let statement = args.get("statement").and_then(Value::as_u64).map(|n| n as usize);
    match access {
        Some((AgentAccess::ReadWrite, _)) => {}
        // Ask before writes (#85): reads run here; a write waits for the
        // user's OK in the agent's terminal, where the card is.
        Some((AgentAccess::AskWrites, engine)) => {
            let text = cx.update(|cx| file.read(cx).sql(cx));
            let all = jnana_db::sql::split_statements(&text, engine);
            let chosen: Vec<&String> = match statement {
                Some(n) => all.get(n.saturating_sub(1)).into_iter().collect(),
                None => all.iter().collect(),
            };
            if chosen.iter().any(|s| !jnana_db::gate::is_plain_read(s, engine)) {
                return Err(json_err(
                    "ask_writes",
                    "on this connection each write waits for the user's OK, which they give in your terminal: run the write there with run (it shows them a dry run and waits). run_file runs only reads here.",
                ));
            }
        }
        _ => {
            return Err(json_err(
                "read_only",
                "running a file needs read and write access on this connection, and yours is read only. Run its statements in your terminal with run, or ask the user to run the file (ask_user).",
            ));
        }
    }
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(RUN_WAIT.as_millis() as u64));
    let (running, count, name, before) = cx.update(|cx| {
        let f = file.read(cx);
        (f.is_running(), f.statement_count(), name_of(&file, cx), f.messages().len())
    });
    if running {
        return Err("the file is running; wait for it".into());
    }
    if let Some(n) = statement
        && (n == 0 || n > count)
    {
        return Err(format!("the file has {count} statements; \"statement\" is 1-based"));
    }
    show(&file, t, cx)?;
    let title = match statement {
        Some(n) => format!("Ran statement {n} of {name}"),
        None => format!("Ran {name}"),
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, "is running this file. Results and Messages show below.", AgentState::Working("Running a file".into()), cx)?;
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
    cx.update_window(t.window, |_, window, cx| {
        file.update(cx, |f, cx| match statement {
            Some(n) => f.run_statement_number(n, window, cx),
            None => f.run_script(window, cx),
        })
    })
    .map_err(window_gone)?;
    let begun = Instant::now();
    let timed_out = loop {
        sleep(cx, Duration::from_millis(100)).await;
        let (running, messages) = cx.update(|cx| (file.read(cx).is_running(), file.read(cx).messages().len()));
        // Done, or never started (a confirmation the user declined).
        if !running && (messages > before || begun.elapsed() > Duration::from_secs(2)) {
            break false;
        }
        if begun.elapsed() > wait {
            break true;
        }
    };
    let out = cx.update(|cx| {
        let f = file.read(cx);
        let messages: Vec<Value> = f
            .messages()
            .iter()
            .skip(before)
            .map(|m| {
                json!({
                    "tone": match m.tone { Tone::Success => "ok", Tone::Error => "error", Tone::Warning => "warning", Tone::Unknown => "unknown", _ => "info" },
                    "title": m.title,
                    "body": m.body,
                })
            })
            .collect();
        let failed = messages.iter().filter(|m| m["tone"] == "error").count();
        let result = f.shown_results().map(|grid| {
            let g = grid.read(cx).delegate();
            let rows = g.export_rows();
            let n = rows.len().min(RESULT_ROWS);
            let shown = rows.only(&(0..n).collect::<Vec<_>>());
            let empty = (g.row_count() == 0).then(|| g.empty_text().title);
            json!({ "rows": g.row_count(), "empty": empty, "tsv": shown.render(TextFormat::Tsv, &Default::default()), "truncated": g.row_count() > RESULT_ROWS || g.truncated() })
        });
        json!({ "step": step, "running": timed_out, "failed": failed, "messages": messages, "result": result })
    });
    let outcome = if timed_out {
        "still running".to_string()
    } else if out["failed"].as_u64().unwrap_or(0) > 0 {
        "failed".to_string()
    } else {
        "done".to_string()
    };
    finish(&file, ix, Some(outcome), cx);
    calm_strip(client, &file, step, cx);
    Ok(out)
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let file = json!({
        "type": ["integer", "string"],
        "description": "A file: its id (from open_file or list_tabs), path, file name or tab title. Default: the latest you opened.",
    });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    vec![
        json!({
            "name": "open_file",
            "description": "Opens a .sql file in the connection's Jnana folder in a query tab, in front, with a strip saying you work there; creates it with text when it doesn't exist. Or, with file instead of path, starts working in a tab the user has open (a query, scratch or table tab; see list_tabs). The user can type in it too. Returns its id and numbered text.",
            "inputSchema": { "type": "object", "properties": {
                "path": { "type": "string", "description": "A name inside the connection's Jnana folder, like fixes/orders.sql" },
                "file": file,
                "text": { "type": "string", "description": "The new file's text (only when it is created)" },
                "terminal": { "type": ["integer", "string"], "description": "One of your terminals; its connection is the file's. Default: the latest." },
                "reason": reason,
            } },
        }),
        json!({
            "name": "read_file",
            "description": "A file's text with 1-based line numbers, unsaved changes included: one you opened, or any open on a connection in agent mode (the user's).",
            "inputSchema": { "type": "object", "properties": { "file": file } },
        }),
        json!({
            "name": "edit_file",
            "description": "Replaces lines start_line..end_line (1-based, inclusive) of a file you opened with text; end_line = start_line - 1 inserts before start_line; empty text deletes. The lines are scrolled to and selected first, then changed through the editor: one ⌘Z undoes it, and the new lines stay selected. Read the file again before the next edit if the user may have typed.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "start_line": { "type": "integer" }, "end_line": { "type": "integer" }, "text": { "type": "string" }, "reason": reason,
            }, "required": ["start_line", "text"] },
        }),
        json!({
            "name": "save_file",
            "description": "Saves a file you opened (files also save by themselves shortly after an edit).",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason } },
        }),
        json!({
            "name": "run_file",
            "description": "Runs a file you opened in its tab, as the user's Run file would (or one statement of it, 1-based), after scrolling to and selecting what runs; the usual confirmations apply. Needs read and write access; with read-only access run statements in your terminal instead. Returns Messages and the first 50 rows of the shown result as TSV.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "statement": { "type": "integer" }, "wait_ms": { "type": "integer" }, "reason": reason,
            }, "required": ["reason"] },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::file_in;
    use std::path::Path;

    #[test]
    fn files_stay_in_the_folder() {
        let folder = Path::new("/j/Shop");
        assert_eq!(file_in(folder, "fixes/orders").unwrap(), Path::new("/j/Shop/fixes/orders.sql"));
        assert_eq!(file_in(folder, "a.SQL").unwrap(), Path::new("/j/Shop/a.SQL"));
        assert_eq!(file_in(folder, "/j/Shop/b.sql").unwrap(), Path::new("/j/Shop/b.sql"));
        assert!(file_in(folder, "../x.sql").is_err());
        assert!(file_in(folder, "/etc/passwd").is_err());
        assert!(file_in(folder, "").is_err());
    }
}
