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

use super::errors::{AgentError, Code, bad_args, busy, client_gone, err, still_opening, window_gone};
use super::tools::{Res, own_terminal, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentState, AgentSteps, Entry};

pub const TOOLS: [&str; 6] = ["open_file", "read_file", "edit_file", "save_file", "run_file", "release_file"];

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
        _ => return None,
    })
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

/// A file the agent may read: its own, or any on a connection in agent mode.
pub(super) fn readable_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    cx.update(|cx| {
        let mut tabs = ws.read(cx).shared_files(cx);
        // The agent's own last, so they win without a "file".
        let mine = Hub::global(cx).read(cx).files(client);
        tabs.retain(|q| !mine.contains(q));
        tabs.extend(mine);
        pick(client, tabs, args, cx).ok_or_else(|| err(Code::NoFile, "no file you may read by that id, path or title: yours, or one open on a connection in agent mode"))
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
            let step = s.next_step(connection);
            let entry = Entry { step: Some(step), by: RunBy::Agent, title: title.to_string(), reason: reason.to_string(), tab: None, block: None, file: Some(file.downgrade()), outcome: None, name: None, sql: None, tag: None, queries: Vec::new() };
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
/// (name, what happened).
fn name_statements(file: &Entity<QueryTab>, starts: &[(usize, String)], agent: &str, t: &Target, cx: &mut AsyncApp) -> Result<Vec<(String, &'static str)>, AgentError> {
    let mut out = Vec::with_capacity(starts.len());
    for (start, name) in starts.iter().rev() {
        let outcome = cx
            .update_window(t.window, |_, window, cx| file.update(cx, |f, cx| f.name_statement_for_agent(*start, name, agent, window, cx)))
            .map_err(window_gone)?;
        out.push((name.clone(), super::names::outcome_word(&outcome)));
    }
    out.reverse();
    Ok(out)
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
        let Some(agent) = Hub::global(cx).read(cx).client_name(client) else { return };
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
        "lines": tab.sql(cx).lines().count(),
        "statements": tab.statement_count(),
        "text": tab.numbered_text(cx),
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
        let named = match engine {
            Some(engine) if !given.trim().is_empty() => {
                let filled = super::names::fill(args, given, engine)?;
                jnana_named = jnana_names(&filled);
                let names = super::names::only_names(&filled);
                let (named, report) = super::names::write_into(given, &names, engine);
                answers = report;
                named
            }
            _ => given.to_string(),
        };
        let text = named.as_str();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| err(Code::Internal, format!("couldn't make {}: {e}", dir.display())))?;
        }
        std::fs::write(&path, text).map_err(|e| err(Code::Internal, format!("couldn't create {}: {e}", path.display())))?;
    }
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    let file = cx
        .update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.open_agent_file(connection, &path, window, cx)))
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the file didn't open (its connection is gone)"))?;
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

/// An open tab (a file, a scratch or a table tab) on a connection in agent
/// mode becomes one the agent works in: in front, with its strip.
fn adopt_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = readable_file(client, args, t, cx)?;
    show(&file, t, cx)?;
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
    Ok(out)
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
    let agent = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).ok_or_else(client_gone)?;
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
    if let Some(engine) = engine
        && !names.is_empty()
    {
        let after = cx.update(|cx| file.read(cx).sql(cx));
        let span = prefix..prefix + text.len();
        let starts: Vec<(usize, String)> =
            super::names::nameable(&after, engine).into_iter().filter(|r| span.contains(&r.start)).map(|r| r.start).zip(names.iter().cloned()).collect();
        answers = name_statements(&file, &starts, &agent, t, cx)?;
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
    let end_at = now.len().saturating_sub(tail_len).max(prefix.min(now.len()));
    let written = now.get(prefix.min(end_at)..end_at).unwrap_or_default().to_string();
    out["written"] = json!(written);
    if written.trim_end() != asked.trim_end() {
        out["written_note"] = json!("What the file has now differs from your text: Jnana adds a name line (-- jnana: …) above each new statement. written is exactly what is there.");
    }
    if let Some(engine) = engine {
        let found = names_in(&now, prefix.min(end_at)..end_at.max(prefix + 1), engine);
        // The report matches the file: a name that is there was written.
        if let Some(naming) = out.get_mut("naming").and_then(Value::as_array_mut) {
            reconcile_naming(naming, &found);
        }
        out["names"] = json!(found);
    }
    Ok(out)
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
    let stmts: Vec<_> = super::names::nameable(&joined, engine).into_iter().filter(|r| r.start >= prefix && r.start < prefix + text.len()).collect();
    let mut edits = Vec::new();
    for (r, name) in stmts.iter().zip(names) {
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

/// `release_file { file }`: the file tab is the user's again.
fn release_file(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
    if args.get("file").is_none_or(Value::is_null) {
        return Err(bad_args("file", "\"file\" is required: the id, handle (f1), path or title of a file tab of yours (see list_tabs)"));
    }
    let file = own_file(client, args, cx)?;
    let title = cx.update(|cx| name_of(&file, cx));
    if cx.update(|cx| file.read(cx).is_running()) {
        return Err(busy("the file is running; wait for it (or stop it) before releasing it"));
    }
    cx.update(|cx| Hub::global(cx).update(cx, |h, cx| h.release_file(client, &file, cx)));
    Ok(json!({ "released": title, "file": file.entity_id().as_u64(), "opened_by": "the user" }))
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
/// ⌘⇧↵; read and write access only.
async fn run_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    if let Some(answer) = super::tools::gate_tab(client, &file, args, t, cx).await? {
        return Ok(answer);
    }
    let reason = str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: one sentence the user reads in Activity"))?.to_string();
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
                return Err(err(
                    Code::ReadOnly,
                    "on this connection each write waits for the user's OK, which they give in your terminal: run the write there with run (it shows them a dry run and waits). run_file runs only reads here.",
                )
                .hint("your access asks before writes here; run the write with run in your terminal"));
            }
        }
        _ => {
            return Err(err(
                Code::ReadOnly,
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
    let agent = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).ok_or_else(client_gone)?;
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
    let answers = name_statements(&file, &starts, &agent, t, cx)?;
    show(&file, t, cx)?;
    let title = match statement {
        Some(n) => format!("Ran statement {n} of {name}"),
        None => format!("Ran {name}"),
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, "is running this file. Results and Messages show below.", AgentState::Working("Running a file".into()), cx)?;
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
    cx.update_window(t.window, |_, window, cx| {
        file.update(cx, |f, cx| {
            // History keeps the agent's reason with the run's name ("Why").
            f.set_next_run_reason(Some(reason.clone()));
            match statement {
                Some(n) => f.run_statement_number(n, window, cx),
                None => f.run_script(window, cx),
            }
        })
    })
    .map_err(window_gone)?;
    let begun = Instant::now();
    // A run clears the tab's Messages when it starts, so the count before
    // says nothing: it ended once it was seen running and stopped, or it
    // never started (a confirmation the user declined).
    let mut started = false;
    let timed_out = loop {
        sleep(cx, Duration::from_millis(100)).await;
        let running = cx.update(|cx| file.read(cx).is_running());
        started |= running;
        if !running && (started || begun.elapsed() > Duration::from_secs(2)) {
            break false;
        }
        if begun.elapsed() > wait {
            break true;
        }
    };
    let _ = before;
    let out = cx.update(|cx| {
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
        let result = f.shown_results().map(|grid| {
            let g = grid.read(cx).delegate();
            let rows = g.export_rows();
            let n = rows.len().min(RESULT_ROWS);
            let shown = rows.only(&(0..n).collect::<Vec<_>>());
            let empty = (g.row_count() == 0).then(|| g.empty_text().title);
            json!({ "rows": g.row_count(), "empty": empty, "tsv": shown.render(TextFormat::Tsv, &Default::default()), "truncated": g.row_count() > RESULT_ROWS || g.truncated() })
        });
        let ran: Vec<Ran> = receipts
            .iter()
            .map(|r| Ran {
                statement: r.statement,
                sql: r.sql.clone(),
                elapsed_ms: r.elapsed.as_millis() as u64,
                body: r.body,
                rows: r.rows,
                affected: r.affected,
            })
            .collect();
        let named_now = f.sql(cx);
        run_file_answer(step, timed_out, &ran, shown_ix, result, error_text.as_deref(), messages, &named_now, engine)
    });
    let mut out = out;
    out["naming"] = names_json(&answers, &jnana_named);
    let outcome = if timed_out {
        "still running".to_string()
    } else if out["failed"].as_u64().unwrap_or(0) > 0 {
        "failed".to_string()
    } else {
        "done".to_string()
    };
    // Writes that wait for Commit in the file's session aren't saved yet.
    let mut out = out;
    if !timed_out {
        let txn = cx.update(|cx| {
            let f = file.read(cx);
            super::tools::transaction_of(f.session_key(cx), f.connection(cx)?, cx)
        });
        let id = file.entity_id().as_u64();
        out["transaction"] = file_transaction(txn, id);
    }
    finish(&file, ix, Some(outcome), cx);
    calm_strip(client, &file, step, cx);
    Ok(out)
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
            let message = match (r.body, r.rows, r.affected) {
                ("rows", Some(n), _) => Some(format!("{n} row{}", if n == 1 { "" } else { "s" })),
                ("affected", _, Some(n)) => Some(format!("{n} row{} changed", if n == 1 { "" } else { "s" })),
                ("error", _, _) => error_text.map(|t| jnana_db::error::without_position(t).lines().next().unwrap_or_default().to_string()),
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
                && error.is_none()
                && let Some(text) = error_text
            {
                let mut e = file_error(text);
                if let Some(at) = super::tools::db_error_of(&text.lines().collect::<Vec<_>>()).and_then(|p| p.position) {
                    let (line, column) = super::tools::line_column(&r.sql, at);
                    e["position"] = json!({ "line": line, "column": column });
                }
                v["error"] = e.clone();
                error = Some(e);
            }
            if i == shown && r.body == "rows" {
                v["result"] = result.clone().unwrap_or(Value::Null);
            }
            v
        })
        .collect();
    let failed = statements.iter().filter(|s| s["status"] == "failed").count();
    let status = if timed_out {
        "running"
    } else if failed > 0 {
        "failed"
    } else {
        "done"
    };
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
            "description": "Opens a .sql file in the connection's Jnana folder in a query tab, in front, with a strip saying you work there; creates it with text when it doesn't exist. Or, with file instead of path, starts working in a tab the user has open (a query, scratch or table tab; see list_tabs). The user can type in it too. With text, name: one per statement, written above each as its -- jnana: comment (Jnana names any you leave out). Returns its id, numbered text and each query's name.",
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
            "description": "A file's text with 1-based line numbers, unsaved changes included: one you opened, or any open on a connection in agent mode (the user's). queries lists each statement with its line and name (its -- jnana: comment; label is Query N for one without a name).",
            "inputSchema": { "type": "object", "properties": { "file": file } },
        }),
        json!({
            "name": "edit_file",
            "description": "Replaces lines start_line..end_line (1-based, inclusive) of a file you opened with text; end_line = start_line - 1 inserts before start_line; empty text deletes. The lines are scrolled to and selected first, then changed through the editor: one ⌘Z undoes it, and the new lines stay selected. Read the file again before the next edit if the user may have typed. name: one for each statement in text (a list for several); Jnana writes it above the query and names any you leave out. A name the user gave the query is kept (\"kept the user's name\"), as is another comment above it (\"kept the existing comment\"); names answers which.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "start_line": { "type": "integer" }, "end_line": { "type": "integer" }, "text": { "type": "string" }, "name": super::names::schema(), "reason": reason,
            }, "required": ["start_line", "text"] },
        }),
        json!({
            "name": "save_file",
            "description": "Saves a file you opened (files also save by themselves shortly after an edit).",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason } },
        }),
        json!({
            "name": "run_file",
            "description": "Runs a file you opened in its tab, as the user's Run file would (or one statement of it, 1-based), after scrolling to and selecting what runs; the usual confirmations apply. Needs read and write access; with read-only access run statements in your terminal instead. name: one per statement that runs (a list for the whole file, null for one that already has a -- jnana: name); Jnana writes each above its statement before the run and names any you leave out. Returns status (done, failed or running) and, when a statement failed, error as run gives it (code, message, sqlstate/db_code, position, db_hint); statements: one entry per statement that ran, with its name, status, rows or rows_changed, message and elapsed_ms (the shown result's first 50 rows as TSV on its entry); names in order; Messages; naming (what happened to each name); and transaction as run gives it ({open: false} when none is open; when its writes wait for the user's Commit, call wait_transaction with this file, never ask_user).",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "statement": { "type": "integer" }, "wait_ms": { "type": "integer" }, "name": super::names::schema(), "reason": reason,
            }, "required": ["reason"] },
        }),
        json!({
            "name": "release_file",
            "description": "Gives a file tab you opened or adopted (the user's scratch, say) back to the user when you are done with it: it is theirs again (list_tabs: opened_by the user), its agent strip goes, and you no longer edit or run it. Your edits stay. A tab you still work in stays yours until you release it or your session ends.",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason }, "required": ["file"] },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Code, edit_args, file_in};
    use serde_json::json;
    use std::path::Path;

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
        let ran = [Ran { statement: Some(0), sql: "SELEC 1".into(), elapsed_ms: 3, body: "error", rows: None, affected: None }];
        let text = "ERROR 42601: syntax error at or near \"SELEC\"\nPOSITION: 1";
        let out = run_file_answer(4, false, &ran, 0, None, Some(text), vec![], "-- jnana: Typo\nSELEC 1;\n", Engine::Postgres);
        assert_eq!((out["status"].as_str(), out["failed"].as_u64()), (Some("failed"), Some(1)));
        assert_eq!(out["error"]["sqlstate"], "42601");
        assert!(!out["error"]["message"].as_str().unwrap().contains("POSITION"));
        assert_eq!(out["error"]["position"], json!({ "line": 1, "column": 1 }));
        assert_eq!(out["statements"][0]["name"], "Typo");
        assert_eq!(out["names"], json!(["Typo"]));
    }

    /// One entry per statement, with its name, rows and time.
    #[test]
    fn run_file_lists_every_statement() {
        let ran = [
            Ran { statement: Some(0), sql: "UPDATE t SET a = 1 WHERE false".into(), elapsed_ms: 2, body: "affected", rows: None, affected: Some(0) },
            Ran { statement: Some(1), sql: "SELECT 42".into(), elapsed_ms: 1, body: "rows", rows: Some(1), affected: None },
        ];
        let text = "-- jnana: Nothing\nUPDATE t SET a = 1 WHERE false;\n-- jnana: Answer\nSELECT 42;\n";
        let shown = json!({ "rows": 1, "tsv": "42" });
        let out = run_file_answer(1, false, &ran, 1, Some(shown.clone()), None, vec![], text, Engine::Postgres);
        assert_eq!(out["status"], "done");
        assert_eq!(out["statements"][0]["message"], "0 rows changed");
        assert_eq!(out["statements"][1]["result"], shown);
        assert_eq!(out["names"], json!(["Nothing", "Answer"]));
    }

    #[test]
    fn a_file_run_s_transaction_names_the_file() {
        assert_eq!(file_transaction(None, 7), json!({ "open": false }));
        let t = file_transaction(Some(json!({ "open": true, "next": "wait_transaction" })), 7);
        assert_eq!((t["file"].as_u64(), t["next_args"]["file"].as_u64()), (Some(7), Some(7)));
    }

    #[test]
    fn a_scratch_saves_itself() {
        let s = save_answer(1, true, None, Some("/x/scratch.sql".into()), true);
        assert_eq!((s["scratch"].as_bool(), s["path"].as_str()), (Some(true), Some("/x/scratch.sql")));
        assert!(save_answer(1, true, None, None, false).get("note").is_none());
    }
}
