//! The agent and the user in one file (phase 9b, docs/PHASE9.md, boards
//! "The agent opens a file" and "Editing a file together"): `open_file`
//! opens (or creates) a `.sql` file in the connection's Jnana folder, in a
//! query tab in front with the agent's strip; `read_file` reads any open
//! file, the user's too, unsaved text included; `edit_file` replaces
//! lines through the editor (one ⌘Z undoes it, the user's cursor stays);
//! `save_file` saves; `run_file` runs the file or one statement as the
//! user's ⌘⇧↵ would (its writes ask on the card; not on a read-only
//! connection). Each is a step.
//!
//! This file keeps the dispatcher, the shared file/step plumbing (finding a
//! tab, `begin_step`/`finish`, the file's JSON) and the tools that act on
//! the text in place: `read_file`, `edit_file`, `save_file`, `release_file`,
//! and the tool schemas. Each concept below has one child module; put new
//! code in the module that owns its concept, not here:
//! - `open`: opening a file, an untitled tab or a table tab, and who opened it.
//! - `file_ops`: `delete_file`, `move_file`, `rename_file` and `file_in`.
//! - `naming`: `-- jnana:` statement names and the text arithmetic around them.
//! - `file_run`: a run's data (`Which`, `FileRun`, `Ran`, `Asked`).
//! - `segments`: starting a run and watching it on the tab.
//! - `run_file`: the `run_file` tool, its gates and its answer's assembly.
//! - `answer`: the answer for the statements that ran.
//! - `unsent`: what did not run, said to the agent and in the tab.
//! - `confirm`: what a run asks the user (the tab's question, the write card).
//! - `settle`: giving a step its last word after the run ends.
//! Text versions (`text_version` and friends) stay here: only read and edit use them.

use std::time::Duration;

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use super::access::AgentAccess;
use jnana_query::{QueryTab, SaveOutcome};
use jnana_terminal::RunBy;
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{AgentError, Code, bad_args, busy, client_gone, err, still_opening, window_gone};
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
        "release_file" => release_file(client, args, t, cx),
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

mod open;
pub(crate) use open::default_schema;
pub(super) use open::{note_agent_opened, opened_by_an_agent, opened_by_user};
use open::{open_file, open_table};
#[cfg(test)]
use open::pick_table;

mod file_ops;
use file_ops::{Change, delete_file, move_or_rename};
#[cfg(test)]
use file_ops::file_in;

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

/// The answer to a call that names the scratch tab or one of its files,
/// both gone: what to use instead, and never another tab in its place.
fn scratch_asked(named: &str, cx: &gpui_kit::App) -> Option<AgentError> {
    let named = named.trim();
    let lower = named.to_lowercase();
    let path = std::path::Path::new(named);
    let old_file = path.is_absolute() && path.extension().is_some_and(|x| x == "sql") && crate::scratch_move::is_old(path);
    if !(lower == "scratch" || lower.ends_with(" scratch") || old_file) {
        return None;
    }
    // The script it became, by the name the move gave it: of the file asked
    // for, of the connection named, or else of each one there was.
    let old_dir = match path.parent() {
        Some(dir) if old_file => dir.to_path_buf(),
        _ => crate::scratch_move::old_dir(cx),
    };
    let profiles = jnana_connections::ProfileStore::global(cx).read(cx);
    let mut scripts: Vec<(String, String)> = Vec::new();
    // Of connections no longer here: in the Jnana folder itself.
    let mut gone: Option<std::path::PathBuf> = None;
    for (old, new) in crate::scratch_move::moved(&old_dir) {
        let stem = old.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let id = Uuid::parse_str(&stem).ok();
        let Some(connection) = id.and_then(|id| profiles.profile(profiles.resolve(id))).map(|p| p.display_name()) else {
            // A deleted connection's file kept its name ("Doomed scratch").
            let asked = if old_file { old == path } else { id.is_none() && lower == stem.to_lowercase() };
            if asked && new.is_file() {
                gone = Some(new);
            }
            continue;
        };
        let asked = if old_file { old == path } else { lower == "scratch" || lower == format!("{} scratch", connection.to_lowercase()) };
        let Some(file) = new.file_name().and_then(|n| n.to_str()).filter(|_| asked && new.is_file()) else { continue };
        let script = (connection, file.to_string());
        if !scripts.contains(&script) {
            scripts.push(script);
        }
    }
    if let Some(new) = gone {
        let file = new.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Some(err(
            Code::NoFile,
            format!(
                "Jnana has no scratch tab any more. That connection is gone; its text is now in \"{file}\" in the Jnana folder ({}). No connection's files include it: the user can open it with File › Open.",
                crate::scripts::display_path(&new)
            ),
        ));
    }
    let became = match scripts.as_slice() {
        [] => "Call open_file with no path for a new untitled tab.".to_string(),
        [(connection, file)] => format!(
            "What was in it is now an ordinary script, {file}, in {connection}'s Jnana folder: open it with open_file {{\"path\": \"{file}\"}}, or call open_file with no path for a new untitled tab."
        ),
        many => format!(
            "What was in it is now in ordinary scripts in the connections' Jnana folders ({}): open one with open_file {{\"path\": \"<name>\", \"connection\": \"<connection>\"}}, or call open_file with no path for a new untitled tab.",
            many.iter().map(|(connection, file)| format!("{file} of {connection}")).collect::<Vec<_>>().join(", ")
        ),
    };
    Some(err(Code::NoFile, format!("Jnana has no scratch tab any more. {became}")))
}

/// A file the agent opened (it may edit, save and run those).
fn own_file(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    cx.update(|cx| {
        let mine = Hub::global(cx).read(cx).files(client);
        if mine.is_empty() {
            return Err(err(Code::NoFile, "you have no file open; call open_file first"));
        }
        let file = pick(client, mine, args, cx).ok_or_else(|| {
            args["file"].as_str().and_then(|named| scratch_asked(named, cx)).unwrap_or_else(|| err(Code::NoFile, "no file of yours by that id, path or title; open_file opens one (the user's too)"))
        })?;
        super::tab_return::remember(client, &file, cx);
        Ok(file)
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
        // No file by that name: its schema tab is said for what it is (phase
        // 34), also to a call that needs the file before its own run.
        let file = pick(client, tabs, args, cx).ok_or_else(|| {
            if let Some(gone) = args["file"].as_str().and_then(|named| scratch_asked(named, cx)) {
                return gone;
            }
            super::schema_tabs::refusal(client, args, true, t, cx)
                .unwrap_or_else(|| err(Code::NoFile, "no open file by that id, path or title (see list_tabs; the user may have closed it)"))
        })?;
        // To open it again, should it be closed.
        super::tab_return::remember(client, &file, cx);
        Ok(file)
    })
}

/// Brings the file's tab to the front: the agent never works out of sight.
pub(super) fn show(file: &Entity<QueryTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)?;
    cx.update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.show_agent_file(file, window, cx))).map_err(window_gone)
}

/// The strip over a tab, and over a file, an agent works in.
const IN_TAB: &str = jnana_ui::system_keys("is working in this tab with you. Its edits are undone with ⌘Z.", "is working in this tab with you. Its edits are undone with Ctrl+Z.");
const IN_FILE: &str = jnana_ui::system_keys("is working in this file with you. Its edits are undone with ⌘Z.", "is working in this file with you. Its edits are undone with Ctrl+Z.");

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
        file.update(cx, |f, cx| {
            f.set_agent_program(&agent);
            f.set_agent_strip(Some((&shown, Some(step), strip)), cx)
        });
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

mod settle;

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

mod naming;
use naming::{jnana_names, line_offset, name_in_file, name_statements, names_in, names_json, naming_from_file, record_names, starts_line, unterminated_above, with_names, written_names};
#[cfg(test)]
use naming::name_author;

/// Back to the resting strip once the step is done.
pub(super) fn calm_strip(client: ClientId, file: &Entity<QueryTab>, step: u32, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(agent) = Hub::global(cx).read(cx).agent_label(client) else { return };
        file.update(cx, |f, cx| f.set_agent_strip(Some((&agent, Some(step), IN_FILE)), cx));
    });
}

pub(super) fn name_of(file: &Entity<QueryTab>, cx: &gpui_kit::App) -> String {
    let tab = file.read(cx);
    tab.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tab.title().to_string())
}

fn file_json(client: ClientId, file: &Entity<QueryTab>, cx: &mut gpui_kit::App) -> Value {
    // 14g: its short handle (f1…); "file" stays the numeric id for one release.
    let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, super::handles::Kind::File, file.entity_id().as_u64()));
    // Its answer carries the text: the agent has seen it.
    saw_text(file, cx);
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

fn read_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = readable_file(client, args, t, cx)?;
    // A read shows the tab, as every act does; it is never held, so it
    // moves nothing while the user decides.
    if super::hold::deciding(t, cx).is_none() {
        show(&file, t, cx)?;
    }
    let mine = cx.update(|cx| Hub::global(cx).read(cx).files(client).contains(&file));
    let engine = engine_of(&file, cx);
    // Changed since the version the agent names, else since it last saw
    // this file (read before the answer's text is noted as seen).
    let since = str_arg(args, "since_version").map(str::to_string).or_else(|| cx.update(|cx| seen_text(&file, cx).map(|t| text_version(&t))));
    let mut out = cx.update(|cx| file_json_named(client, &file, engine, cx));
    out["yours"] = json!(mine);
    let version = out["version"].as_str().unwrap_or_default().to_string();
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
        let txn = super::tools::transaction_of_file(f, cx);
        (f.sql(cx), txn)
    });
    let settings = cx.update(|cx| file.read(cx).server_settings(cx));
    let all = jnana_db::sql::split_statements_in(&text, engine, settings);
    let sql = all.get(n.wrapping_sub(1)).cloned().ok_or_else(|| bad_args("statement", format!("the file has {} statements; \"statement\" is 1-based", all.len())))?;
    // Nor explained or exported with letters that couldn't be read.
    if cx.update(|cx| file.read(cx).unreadable(&sql)) {
        return Err(err(Code::UnsavedChanges, jnana_query::UNREADABLE_STATEMENT));
    }
    let cut = naming::Cut { engine, settings };
    Ok(Some(FileStatement { name: name_in_file(&text, n - 1, cut), sql, txn: txn.filter(|t| t["open"] == json!(true)) }))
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

/// The text each file had when an agent last saw it: as an answer gave it,
/// or as its own edit or run left it.
#[derive(Default)]
struct SeenTexts(std::collections::HashMap<gpui_kit::EntityId, String>);
impl gpui_kit::Global for SeenTexts {}

fn seen_text(file: &Entity<QueryTab>, cx: &gpui_kit::App) -> Option<String> {
    cx.try_global::<SeenTexts>()?.0.get(&file.entity_id()).cloned()
}

/// Notes the file's text as seen. An empty one isn't noted: it may not have
/// loaded yet, and would read as the user's change.
fn saw_text(file: &Entity<QueryTab>, cx: &mut gpui_kit::App) {
    let text = file.read(cx).sql(cx);
    if !text.is_empty() {
        cx.default_global::<SeenTexts>().0.insert(file.entity_id(), text);
    }
}

/// The text on disk as seen, for a tab that hasn't loaded it yet.
fn saw_file(file: &Entity<QueryTab>, text: String, cx: &mut gpui_kit::App) {
    if file.read(cx).sql(cx).is_empty() && !text.is_empty() {
        cx.default_global::<SeenTexts>().0.insert(file.entity_id(), text);
    }
}

/// `changed_by_user` for an answer: what the user changed in the file since
/// the agent last saw it.
fn changed_by_user(file: &Entity<QueryTab>, cx: &gpui_kit::App) -> Option<Value> {
    changed_lines(&seen_text(file, cx)?, &file.read(cx).sql(cx))
}

/// Lines of a change shown at most, each side.
const CHANGED_LINES: usize = 20;

/// The span of lines that differs between `seen` and `now`: what was there
/// and what is there.
fn changed_lines(seen: &str, now: &str) -> Option<Value> {
    let (was, is): (Vec<&str>, Vec<&str>) = (seen.lines().collect(), now.lines().collect());
    if was == is {
        return None;
    }
    let head = was.iter().zip(&is).take_while(|(a, b)| a == b).count();
    let tail = was[head..].iter().rev().zip(is[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let span = |lines: &[&str]| {
        let mut shown = lines.iter().take(CHANGED_LINES).copied().collect::<Vec<_>>().join("\n");
        if lines.len() > CHANGED_LINES {
            shown.push_str(&format!("\n… {} more lines", lines.len() - CHANGED_LINES));
        }
        shown
    };
    Some(json!({
        "message": "The user changed this file since you last read or wrote it.",
        "from_line": head + 1,
        "was": span(&was[head..was.len() - tail]),
        "now": span(&is[head..is.len() - tail]),
    }))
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
    // Never written: an edit would stay in the tab and read as saved.
    if cx.update(|cx| file.read(cx).not_utf8()) {
        show(&file, t, cx)?;
        let name = cx.update(|cx| name_of(&file, cx));
        return Err(err(Code::UnsavedChanges, format!("{name} isn't UTF-8 text: Jnana can't save it without damaging its letters, so nothing was edited. read_file and run_file still work; the user can save a UTF-8 copy with Save as….")));
    }
    // An edit now would mix a third text into the user's choice.
    if cx.update(|cx| file.read(cx).changed_on_disk()) {
        show(&file, t, cx)?;
        return Err(changed_on_disk(&file, "nothing was edited", cx));
    }
    if let Some(refused) = deleted(&file, "nothing was edited", cx) {
        show(&file, t, cx)?;
        return Err(refused);
    }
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
    let settings = cx.update(|cx| file.read(cx).server_settings(cx));
    // New SQL never runs into a statement above that has no terminator
    // (it would become part of it): the agent ends that one first.
    if let Some(engine) = engine
        && let Some(line) = unterminated_above(&before, prefix, naming::Cut { engine, settings })
        && !text.trim().is_empty()
        && !text.trim_start().starts_with(';')
    {
        return Err(err(Code::BadArgs, format!("the statement above (ending on line {line}) has no terminator, so your text would run into it")).hint(format!(
            "add {} at the end of line {line} first (edit_file that line), or put your text before that statement",
            if engine == jnana_db::Engine::Oracle { "; (or a / line after a PL/SQL block)" } else { ";" }
        )));
    }
    let asked = text.clone();
    // Said on the answer: the user's lines this edit may be writing over.
    let users = cx.update(|cx| changed_by_user(&file, cx));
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
    let (step, ix) = begin_step(client, &file, &what, &reason, jnana_ui::system_keys("is editing this file with you. ⌘Z undoes its edit.", "is editing this file with you. Ctrl+Z undoes its edit."), AgentState::Working("Editing a file".into()), cx)?;
    // The lines come into view, selected, before they change.
    cx.update_window(t.window, |_, window, cx| file.update(cx, |f, cx| f.reveal_lines(start, end.max(start), window, cx))).map_err(window_gone)?;
    sleep(cx, LOOK).await;
    // Asked again right before the edit: the file may have gone meanwhile.
    if let Some(refused) = deleted(&file, "nothing was edited", cx) {
        finish(&file, ix, Some("not edited".into()), cx);
        return Err(refused);
    }
    if cx.update(|cx| file.read(cx).changed_on_disk()) {
        finish(&file, ix, Some("not edited".into()), cx);
        return Err(changed_on_disk(&file, "nothing was edited", cx));
    }
    // The lines go by number: only into the text they were read from.
    if cx.update(|cx| file.read(cx).sql(cx)) != before {
        finish(&file, ix, Some("not edited".into()), cx);
        let moved = err(Code::UnsavedChanges, format!("{name} changed just as the edit was about to be made, so nothing was edited: the line numbers may be off."));
        return Err(moved.hint("read_file again, then edit with its version"));
    }
    cx.update(|cx| super::session_state::news::agent_did(client, jnana_connections::acts::Did::Edited, file.entity_id(), cx));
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
        let cut = naming::Cut { engine, settings };
        let found = names_in(&now, span.clone(), cut);
        // The report is read back from the file: never a name that isn't
        // there, and never another's for the agent's own.
        if !answers.is_empty() || !names.is_empty() {
            out["naming"] = naming_from_file(&now, span, &names, &jnana_named, cut);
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
    cx.update(|cx| saw_text(&file, cx));
    if let Some(users) = users {
        out["changed_by_user"] = users;
    }
    Ok(out)
}

fn save_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    show(&file, t, cx)?;
    // Being checked counts: writing now would answer the question unasked.
    if cx.update(|cx| file.read(cx).changed_on_disk()) {
        return Err(changed_on_disk(&file, "nothing was saved", cx));
    }
    let name = cx.update(|cx| name_of(&file, cx));
    if let Some(refused) = deleted(&file, "nothing was saved", cx) {
        return Err(refused);
    }
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let (step, ix) = begin_step(client, &file, &format!("Saved {name}"), &reason, IN_FILE, AgentState::Idle, cx)?;
    let outcome = cx.update(|cx| file.update(cx, |f, cx| f.save_now(cx)));
    // A file that is never written: "saved" would be untrue with no edits too.
    let never = cx.update(|cx| file.read(cx).not_utf8());
    let (saved, error) = match outcome {
        SaveOutcome::NothingToSave if never => (false, Some(format!("{name} isn't UTF-8 text, so Jnana never writes it: nothing was written. The user can save a UTF-8 copy with Save as…."))),
        SaveOutcome::Saved | SaveOutcome::NothingToSave => (true, None),
        SaveOutcome::NeedsLocation => (false, Some(jnana_ui::system_keys("the tab has no file yet; the user saves it with ⌘S", "the tab has no file yet; the user saves it with Ctrl+S").to_string())),
        SaveOutcome::Failed(e) => (false, Some(e)),
    };
    finish(&file, ix, Some(if saved { "saved".into() } else { "not saved".into() }), cx);
    let path = cx.update(|cx| file.read(cx).file_path().map(|p| p.display().to_string()));
    Ok(save_answer(step, saved, error, path))
}


/// Only the user brings back a file someone deleted or moved away: over one,
/// whatever of the agent's would write it is refused.
fn deleted(file: &Entity<QueryTab>, what: &str, cx: &mut AsyncApp) -> Option<AgentError> {
    cx.update(|cx| {
        file.update(cx, |f, cx| f.check_disk_now(cx));
        file.read(cx).file_gone().then(|| {
            let name = name_of(file, cx);
            err(Code::UnsavedChanges, format!("{name} was deleted or moved by another program, so {what}. The tab keeps the text; the user decides whether to write it back."))
        })
    })
}

/// The refusal over a file changed on disk under unsaved edits: only the
/// user says which text stays. Their tab's question is brought into sight.
fn changed_on_disk(file: &Entity<QueryTab>, what: &str, cx: &mut AsyncApp) -> AgentError {
    cx.update(|cx| {
        file.update(cx, |f, cx| f.bring_file_bar_into_sight(cx));
        let name = name_of(file, cx);
        err(Code::UnsavedChanges, format!("{name} changed on disk under unsaved edits, so {what}. The user chooses Reload or Keep mine in its tab; call again after that. read_file still works: it gives the tab's text, not the disk's."))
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

/// `release_file { file }`: the file tab is the user's again.
fn release_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    if args.get("file").is_none_or(Value::is_null) {
        return Err(bad_args("file", "\"file\" is required: the id, handle (f1), path or title of a file tab of yours (see list_tabs)"));
    }
    let file = own_file(client, args, cx)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let title = cx.update(|cx| name_of(&file, cx));
    if cx.update(|cx| file.read(cx).is_running()) {
        return Err(busy("the file is running; wait for it (or stop it) before releasing it"));
    }
    show(&file, t, cx)?;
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
        super::session_state::news::gave_back(client, file.entity_id(), cx);
        Hub::global(cx).update(cx, |h, cx| h.release_file(client, &file, cx));
        // Its part of the file's open transaction is let go of too.
        let key = file.read(cx).own_session_key(cx);
        if let Some(session) = key.and_then(|k| jnana_connections::ConnectionRegistry::global(cx).read(cx).user_session(k)) {
            session.release_to_user();
        }
        file.update(cx, |f, cx| f.set_released(Some((&shown, &at)), cx));
    });
    let mut out = json!({ "released": title, "file": file.entity_id().as_u64(), "opened_by": "the user", "edits_kept": true });
    if let Some((n, _)) = step {
        out["step"] = json!(n);
    }
    Ok(out)
}

/// `save_file`'s answer: saved or why not, and where.
fn save_answer(step: u32, saved: bool, error: Option<String>, path: Option<String>) -> Value {
    json!({ "step": step, "saved": saved, "error": error, "path": path })
}

mod file_run;
mod left;
mod unsent;
use unsent::WAITING_OUTCOME;
mod confirm;
pub(super) use confirm::first_confirm;
mod segments;
mod answer;
mod run_file;
use run_file::run_file;
#[cfg(test)]
use answer::{file_transaction, run_file_answer};
#[cfg(test)]
use confirm::{file_confirm_outcome, possible_reasons, terminated_for};
#[cfg(test)]
use file_run::{Asked, FileRun, Ran, Which};
#[cfg(test)]
use segments::{plan_segments, run_segments};
#[cfg(test)]
use unsent::{CONNECTING_AFTER_WHY, CONNECT_WHY, REFUSED_WHY, connecting_answer, list_unsent_in_tab, still_to_run, unsent_cause, unsent_json};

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
            "description": "Query tab: queries kept in a file, to explore, change data or write a migration, saved and run again. Opens a .sql file in the connection's Jnana folder in a query tab, in front, with a strip saying you work there; creates it with text when it doesn't exist (text needs a path). Or, with file instead of path, starts working in a tab the user has open (see list_tabs). With neither, opens a new untitled query tab, empty (save_file later needs a path). The user can type in it too. With text, name: one per statement, written above each as its -- jnana: comment (Jnana names any you leave out). A file you released is opened again by its path. Returns its id, numbered text and each query's name.",
            "inputSchema": { "type": "object", "properties": {
                "path": { "type": "string", "description": "A name inside the connection's Jnana folder, like fixes/orders.sql" },
                "file": file,
                "text": { "type": "string", "description": "The new file's text (only with a path, when it is created)" },
                "connection": { "type": "string", "description": "The connection's name or id. Default: your terminal's; required with no terminal." },
                "name": super::names::schema(),
                "terminal": { "type": ["integer", "string"], "description": "One of your terminals; its connection is the file's. Default: the latest." },
                "reason": reason,
            } },
        }),
        json!({
            "name": "read_file",
            "description": "A file's text with 1-based line numbers, unsaved changes included: one you opened, or any the user has open. Its tab comes to the front. If the tab was closed since, give its handle or path: Jnana opens it again and says so (reopened); edit_file, run_file and the table tools do the same.queries lists each statement with its line and name (its -- jnana: comment; label is Query N for one without a name).",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "since_version": { "type": "string", "description": "A version from an earlier read_file or edit_file: changed_since says whether the text changed since then (default: since your last read or edit of this file). Every answer has the text's version; user_typing is true while the user's cursor is in the editor and the text moved since you last saw it." },
            } },
        }),
        json!({
            "name": "edit_file",
            "description": "Replaces lines start_line..end_line (1-based, inclusive) of a file you opened with text; end_line = start_line - 1 inserts before start_line; empty text deletes. The lines are scrolled to and selected first, then changed through the editor: one undo takes it back, and the new lines stay selected. Read the file again before the next edit if the user may have typed. name: one for each statement in text (a list for several); Jnana writes it above the query and names any you leave out. A name the user gave the query is kept (\"kept the user's name\"), as is another comment above it (\"kept the existing comment\"); names answers which. saving: autosave's write is pending; unsaved stays true until it lands.",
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
            "description": "Runs a file you opened in its tab, as the user's Run file would (or one statement of it, 1-based), after scrolling to and selecting what runs. Jnana's own questions (no WHERE, TRUNCATE, a statement that commits by itself) never stop your statements: the write card or Always allow writes decides, and the file runs to its end (confirmation.answer not_asked). A failure, Jnana refusing a statement (nothing of it sent), or wait_ms ending, stops the run: what was never sent is in not_run, each with why (a refused statement says so); a statement that ran is never in not_run. While any question for the user is open in the window, other calls that act are refused with user_prompt_open. Refused on a read-only connection; there run its reads in your terminal instead. Reads run at once. When what runs writes, the user is asked first (unless they always allow your writes here) on one write card in your terminal on this connection (open_terminal there first), before anything in the file runs: it covers every write you chose. Allow runs the file as above; Deny or Esc runs nothing at all, its reads included: status declined, no_answer or cancelled, card_covered (what the card covered) and not_run (every statement, each with why). A statement no server can parse (no statement verb) gets no card: the server's error comes back. name: one per statement that runs (a list for the whole file, null for one that already has a -- jnana: name); Jnana writes each above its statement before the run and names any you leave out. Returns status (done; failed when every statement that ran failed; completed_with_errors when some did; running; or waiting_for_connection when wait_ms ended while Jnana was still connecting: the statements waiting list status waiting_for_connection, none of them has started or been sent, they run once the connection opens unless the connect fails or the user stops waiting, and nothing after them is sent), failed (how many) and message (\"1 of 3 statements failed: …\") and, when a statement failed, error as run gives it (code, message, sqlstate/db_code, position, db_hint); statements: one entry per statement that ran, with its name, status, rows or rows_changed, message and elapsed_ms (the shown result's first 50 rows as TSV on its entry); names in order; messages (what Jnana said about the run: tone, title, body); naming (what happened to each name); and transaction as run gives it ({open: false} when none is open; when its writes wait for the user's Commit, call wait_transaction with this file).",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "statement": { "type": "integer" }, "wait_ms": { "type": "integer" }, "name": super::names::schema(), "reason": reason,
            }, "required": ["reason"] },
        }),
        json!({
            "name": "release_file",
            "description": "Gives a file tab you opened or adopted back to the user when you are done with it: it is theirs again (list_tabs: opened_by the user), its agent strip gives way to \"Yours · {you} released this file at 15:20. Its edits stay; undo them with {the undo key}.\", the release is a step in Activity (step in the answer), and you no longer edit or run it. Your edits stay. A tab you still work in stays yours until you release it or your session ends.",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason }, "required": ["file"] },
        }),
        json!({
            "name": "open_table",
            "description": "Table tab: one table's data, to look at and edit. Opens its tab (as the sidebar does), in front, held by you: table_query, table_read, table_mark and table_edit then work in it (table_commit or table_rollback ends your edits), and the user can filter, sort and edit too. One tab per table and connection: an open one is reused. Needs access to the connection. Returns step, handle, table, rows shown (truncated when more) and columns.",
            "inputSchema": { "type": "object", "properties": {
                "table": { "type": "string", "description": "schema.name, or name" },
                "connection": { "type": "string", "description": "The connection's name or id. Default: your terminal's; required when you have no terminal open." },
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

    use super::{Ran, file_transaction, names_in, run_file_answer, unterminated_above};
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

    /// The names report reads the file back: a name written is found.
    #[test]
    fn the_naming_report_matches_the_file() {
        let text = "SELECT 1;\n\n-- jnana: Typo\nSELEC 1;\n";
        let found = names_in(text, 10..text.len(), Engine::Postgres);
        assert_eq!(found, vec![json!({ "line": 4, "name": "Typo" })]);
    }

    /// A failed file statement: status failed and run's error shape.
    #[test]
    fn run_file_says_a_sql_error() {
        let ran = [Ran { statement: Some(0), sql: "SELEC 1".into(), elapsed_ms: 3, body: "error", rows: None, affected: None, error_text: None, cancelled_here: false, position: None, result: None, printed: None }];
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
            Ran { statement: Some(0), sql: "UPDATE t SET a = 1 WHERE false".into(), elapsed_ms: 2, body: "affected", rows: None, affected: Some(0), error_text: None, cancelled_here: false, position: None, result: None, printed: None },
            Ran { statement: Some(1), sql: "SELECT 42".into(), elapsed_ms: 1, body: "rows", rows: Some(1), affected: None, error_text: None, cancelled_here: false, position: None, result: None, printed: None },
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
            Ran { statement: Some(0), sql: "SELECT 1".into(), elapsed_ms: 1, body: "rows", rows: Some(1), affected: None, error_text: None, cancelled_here: false, position: None, result: Some(rows.clone()), printed: None },
            Ran { statement: Some(1), sql: "SELECT nope".into(), elapsed_ms: 1, body: "error", rows: None, affected: None, error_text: Some("ERROR 42703: column \"nope\" does not exist".into()), cancelled_here: false, position: Some(7), result: None, printed: None },
            Ran { statement: Some(2), sql: "SELEC 2".into(), elapsed_ms: 1, body: "error", rows: None, affected: None, error_text: Some("ERROR 42601: syntax error at or near \"SELEC\"".into()), cancelled_here: false, position: Some(0), result: None, printed: None },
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
        // What takes effect at once, or commits nothing on MariaDB, hides no
        // later statement's question: each is asked about on its own.
        let open = GateState { txn: Some(jnana_db::TxnId::for_test(1)), open: Some((1, false)), ..idle };
        for first in ["PURGE BINARY LOGS BEFORE NOW()", "SET GLOBAL read_only = 1", "KILL 7", "CACHE INDEX t IN default"] {
            for (second, state) in [("DROP TABLE x", idle), ("DROP TABLE x", open), ("DELETE FROM t", idle), ("DELETE FROM t", open)] {
                assert_eq!(super::first_confirm(&s(&[first, second]), Engine::MySql, mode, prefs, state).map(|(i, _)| i), Some(0), "{first}; {second}");
                assert!(!super::possible_reasons(first, Engine::MySql).is_empty(), "{first}");
                assert!(!super::possible_reasons(second, Engine::MySql).is_empty(), "{second}");
            }
        }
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
                let all = run_segments(&file, segments, &statements(), Some("r1".into()), "f1", "Fix the totals", None, wait, &|_| None, window, &mut cx)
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

        /// The tab asks as it sends: a file that no longer holds what the
        /// card showed sends nothing of the run, whenever the change came.
        #[gpui_kit::test]
        fn a_part_is_not_sent_once_the_file_differs_from_the_card(cx: &mut TestAppContext) {
            let (tab, mut vcx, sent, window) = file_tab(cx);
            let card = jnana_query::CardSql::new("SELECT 9;", None, Engine::Postgres);
            let file = tab.clone();
            let done: Done = Rc::default();
            let out = done.clone();
            vcx.spawn(move |mut cx: gpui_kit::AsyncApp| async move {
                let segments = plan_segments(None, &statements(), Engine::Postgres);
                let all = run_segments(&file, segments, &statements(), None, "f1", "Fix the totals", Some(&card), Duration::from_secs(20), &|_| None, window, &mut cx)
                    .await
                    .expect("the window is open");
                *out.borrow_mut() = Some(all);
            })
            .detach();
            let all = finished(&mut vcx, &done);
            assert!(sent.borrow().is_empty(), "nothing was sent: {:?}", sent.borrow());
            assert_eq!((all.halted, all.unsent), (Some(super::super::segments::CARD_CHANGED), Some(1)));
            assert!(tab.read_with(&vcx, |t, _| t.off_card() && t.not_sent_notes().iter().any(|n| n.title == "Not run: the file changed")));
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
                cancelled_here: false,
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

        /// A statement cancelled by someone ends with an error that is no
        /// failure: both sides say "stopped". The same error nobody asked
        /// for (a server's own statement timeout) is a failure.
        #[gpui_kit::test]
        fn a_cancelled_statement_is_told_as_stopped_and_a_timeout_as_failed(cx: &mut TestAppContext) {
            let (tab, mut vcx, _sent, _window) = file_tab(cx);
            let cancelled = super::super::Ran {
                statement: Some(0),
                sql: String::new(),
                elapsed_ms: 0,
                body: "error",
                rows: None,
                affected: None,
                error_text: Some("ERROR 57014".into()),
                cancelled_here: false,
                position: None,
                result: None,
                printed: None,
            };
            let all = FileRun { unsent: Some(2), ran: vec![cancelled.clone()], stopped: true, ..FileRun::default() };
            assert_eq!(super::super::unsent_cause(&all, &[]), jnana_query::Unsent::Stopped);
            let agent = agent_side(&tab, &mut vcx, &all);
            assert!(agent.iter().all(|v| v["why"] == serde_json::json!("not sent: the file run was stopped before its turn")), "{agent:?}");
            assert_eq!(the_two_accounts(&tab, &mut vcx, &all), (vec![2, 3, 4, 5], vec![2, 3, 4, 5]));

            let timed_out = FileRun { unsent: Some(2), ran: vec![cancelled], ..FileRun::default() };
            assert_eq!(super::super::unsent_cause(&timed_out, &[]), jnana_query::Unsent::Failed);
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
                cancelled_here: false,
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

        /// The user closes the tab while the file still waits for its
        /// connection: nothing was sent, and the agent is told who closed it.
        #[gpui_kit::test]
        fn a_tab_closed_while_connecting_sends_nothing_and_says_so(cx: &mut TestAppContext) {
            let (tab, mut vcx, _, run) = connecting_file_run(cx, Duration::from_secs(20));
            tab.update(&mut vcx, |t, cx| t.leave_run(cx));
            let all = finished(&mut vcx, &run);
            assert_eq!(all.left, Some(jnana_query::Left::TabClosed));
            assert!(all.ran.is_empty(), "nothing ran");
            assert_eq!(all.unsent, Some(1));
            let told = agent_side(&tab, &mut vcx, &all);
            assert_eq!(told.len(), statements().len());
            assert!(told.iter().all(|v| v["why"].as_str().is_some_and(|w| w.contains("closed the file's tab"))), "{told:?}");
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
