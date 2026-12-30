//! Query tab tools: new_query_tab, editor_set, run, query_read and
//! grid_action. They go through the tab's own entry points (the ones its
//! keys, buttons and menus call) and read what it shows.

use std::time::{Duration, Instant};

use gpui_kit::component::input::{MoveToEnd, Position};
use gpui_kit::component::table::TableState;
use gpui_kit::{App, AsyncApp, ClipboardItem, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_query::{
    EditAvailability, ExportFormat, FormatOptions, GridRequest, PendingChange, QueryTab, QueryTabEvent, ResultRows, ResultsGrid, TextFormat,
};
use serde_json::{Value, json};

use super::Target;
use super::tools::{Res, resolve_connection, in_window, required, sleep, str_arg, workspace};
use crate::Workspace;

/// `run`'s default wait for the run to end.
const RUN_TIMEOUT_MS: u64 = 30_000;
/// Rows `query_read` returns unless asked for more.
const ROWS_SHOWN: u64 = 50;
/// Characters of copied text a reply carries.
const COPY_SHOWN: usize = 20_000;

/// The query tab named by `query` (its tab id from app_state, or its
/// title), else the one in front.
pub(super) fn resolve_query(args: &Value, ws: &Entity<Workspace>, cx: &App) -> Result<Entity<QueryTab>, String> {
    let w = ws.read(cx);
    let tabs = w.all_query_tabs();
    match args.get("query") {
        None | Some(Value::Null) => w.front_query().ok_or_else(|| "no query tab in front; pass \"query\"".to_string()),
        Some(Value::Number(n)) => {
            let n = n.as_u64().unwrap_or(u64::MAX);
            tabs.into_iter().find(|t| t.entity_id().as_u64() == n).ok_or_else(|| format!("no query tab {n}"))
        }
        Some(Value::String(s)) => {
            let s = s.trim();
            if let Ok(n) = s.parse::<u64>()
                && let Some(t) = tabs.iter().find(|t| t.entity_id().as_u64() == n)
            {
                return Ok(t.clone());
            }
            tabs.into_iter().find(|t| t.read(cx).title().as_ref() == s).ok_or_else(|| format!("no query tab {s}"))
        }
        Some(other) => Err(format!("\"query\" must be a tab id or a title, not {other}")),
    }
}

/// Brings the tab to the front, as its link in a waiting panel does.
fn show(tab: &Entity<QueryTab>, cx: &mut AsyncApp) {
    let id = tab.entity_id();
    cx.update(|cx| tab.update(cx, |_, cx| cx.emit(QueryTabEvent::ShowTab(id))));
}

/// What a run leaves the tab waiting on: running, waiting for a
/// connection, explaining.
fn busy(tab: &Entity<QueryTab>, cx: &App) -> bool {
    let t = tab.read(cx);
    t.is_running() || t.waiting_for().is_some() || t.is_explaining()
}

/// Waits until the tab is idle; whether it timed out.
pub(super) async fn wait_done(tab: &Entity<QueryTab>, wait: Duration, cx: &mut AsyncApp) -> bool {
    let started = Instant::now();
    loop {
        if !cx.update(|cx| busy(tab, cx)) {
            return false;
        }
        if started.elapsed() > wait {
            return true;
        }
        sleep(cx, Duration::from_millis(50)).await;
    }
}

pub(super) async fn new_query_tab(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let connection = match str_arg(args, "connection") {
        Some(arg) => {
            let arg = arg.to_string();
            cx.update(|cx| resolve_connection(&arg, cx))?
        }
        None => cx.update(|cx| ws.read(cx).front_connection()).ok_or("no connection in front; pass \"connection\"")?,
    };
    let sql = args.get("sql").and_then(Value::as_str).unwrap_or_default().to_string();
    let before: Vec<u64> = cx.update(|cx| ws.read(cx).all_query_tabs().iter().map(|q| q.entity_id().as_u64()).collect());
    in_window(t, cx, |window, cx| ws.update(cx, |w, cx| w.open_sql_on(connection, sql, false, window, cx)))?;
    let tab = cx
        .update(|cx| ws.read(cx).all_query_tabs().into_iter().find(|q| !before.contains(&q.entity_id().as_u64())))
        .ok_or("no query tab opened (is the connection saved?)")?;
    if args.get("run").and_then(Value::as_bool) == Some(true) {
        let mut run_args = args.clone();
        run_args["query"] = json!(tab.entity_id().as_u64());
        return run(&run_args, t, cx).await;
    }
    Ok(cx.update(|cx| json!({ "query": tab.entity_id().as_u64(), "title": tab.read(cx).title().to_string(), "connection": connection.to_string() })))
}

pub(super) fn editor_set(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let text = args.get("text").and_then(Value::as_str).ok_or("\"text\" is required")?.to_string();
    let tab = cx.update(|cx| resolve_query(args, &ws, cx))?;
    show(&tab, cx);
    let cursor = args.get("cursor").cloned();
    in_window(t, cx, |window, cx| {
        let editor = tab.read(cx).editor().clone();
        // As a paste over everything: the tab sees the edit (statements,
        // autosave), and ⌘Z undoes it.
        editor.update(cx, |e, cx| {
            e.replace_all(text, window, cx);
            match &cursor {
                // 1-based, as the status bar shows it.
                Some(Value::Object(c)) => {
                    let line = c.get("line").and_then(Value::as_u64).unwrap_or(1).max(1) as u32 - 1;
                    let col = c.get("col").and_then(Value::as_u64).unwrap_or(1).max(1) as u32 - 1;
                    e.set_cursor_position(Position::new(line, col), window, cx);
                }
                _ => e.focus(window, cx),
            }
        });
        if matches!(&cursor, Some(Value::String(s)) if s == "end") {
            window.dispatch_action(Box::new(MoveToEnd), cx);
        }
    })?;
    Ok(cx.update(|cx| {
        let t = tab.read(cx);
        let pos = t.editor().read(cx).cursor_position();
        json!({
            "query": tab.entity_id().as_u64(),
            "statements": t.statement_count(),
            "cursor": { "line": pos.line + 1, "col": pos.character + 1 },
            "cursor_statement": t.cursor_statement_number(),
        })
    }))
}

pub(super) async fn run(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let tab = cx.update(|cx| resolve_query(args, &ws, cx))?;
    if cx.update(|cx| busy(&tab, cx)) {
        return Err("the tab is still running; press escape or wait".into());
    }
    show(&tab, cx);
    let mode = str_arg(args, "mode").unwrap_or("statement").to_string();
    let number = args.get("statement").and_then(Value::as_u64);
    in_window(t, cx, |window, cx| {
        tab.update(cx, |q, cx| match (mode.as_str(), number) {
            ("statement", Some(n)) => {
                q.run_statement_number(n.saturating_sub(1) as usize, window, cx);
                Ok(())
            }
            ("statement", None) => {
                q.run_statement(window, cx);
                Ok(())
            }
            ("script", _) => {
                q.run_script(window, cx);
                Ok(())
            }
            ("explain", _) => {
                q.explain(false, window, cx);
                Ok(())
            }
            ("analyze", _) => {
                q.explain(true, window, cx);
                Ok(())
            }
            ("table", _) => {
                q.run_table_query(window, cx);
                Ok(())
            }
            (other, _) => Err(format!("mode {other}: use statement, script, explain, analyze or table")),
        })
    })??;
    // The run starts on the next turn of the loop (or waits for its
    // connection); give it that turn before watching it.
    sleep(cx, Duration::from_millis(100)).await;
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(RUN_TIMEOUT_MS));
    let timed_out = wait_done(&tab, wait, cx).await;
    let mut out = cx.update(|cx| read_query(&tab, args, cx));
    out["timed_out"] = json!(timed_out);
    Ok(out)
}

pub(super) fn query_read(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let tab = cx.update(|cx| resolve_query(args, &ws, cx))?;
    Ok(cx.update(|cx| read_query(&tab, args, cx)))
}

/// A data column of the shown grid by name (any case) or 0-based index.
fn column_of(grid: &ResultsGrid, arg: Option<&Value>) -> Result<usize, String> {
    match arg {
        Some(Value::Number(n)) => {
            let c = n.as_u64().unwrap_or(u64::MAX) as usize;
            (c < grid.columns().len()).then_some(c).ok_or(format!("no column {c}; the result has {}", grid.columns().len()))
        }
        Some(Value::String(s)) => grid
            .column_index(s)
            .or_else(|| grid.columns().iter().position(|c| c.name.eq_ignore_ascii_case(s)))
            .ok_or(format!("no column {s}")),
        _ => Err("\"column\" (a name or an index) is required".into()),
    }
}

/// `changes`: the grid's uncommitted changes, listed under their rows.
fn grid_json(table: &Entity<TableState<ResultsGrid>>, changes: &[PendingChange], offset: usize, count: usize, cx: &App) -> Value {
    let state = table.read(cx);
    let grid = state.delegate();
    let hidden = grid.hidden_columns();
    let pinned = grid.pinned_columns();
    let columns: Vec<Value> = grid
        .columns()
        .iter()
        .enumerate()
        .map(|(c, col)| {
            json!({
                "index": c,
                "name": col.name,
                "type": col.type_name,
                "sort": grid.sort_of(c).map(|desc| if desc { "desc" } else { "asc" }),
                "pinned": pinned.iter().position(|p| *p == c),
                "hidden": hidden.contains(&c),
                "shown_at": grid.table_col(c).map(|tc| tc - grid.lead()),
            })
        })
        .collect();
    let rows: Vec<Value> = (offset..grid.row_count().min(offset + count))
        .map(|r| {
            let cells: Vec<Value> = grid
                .columns()
                .iter()
                .enumerate()
                .map(|(c, col)| json!(grid.value(r, c).map(|v| jnana_query::cut_for_agent(&col.type_name, v.to_string()))))
                .collect();
            let mut row = json!({ "row": r, "cells": cells });
            let edits: Vec<Value> = changes
                .iter()
                .filter(|p| p.row == Some(r))
                .map(|p| json!({ "column": p.column, "value": p.new, "state": format!("{:?}", p.state) }))
                .collect();
            if !edits.is_empty() {
                row["edits"] = json!(edits);
            }
            if grid.is_picked(r) {
                row["picked"] = json!(true);
            }
            row
        })
        .collect();
    let unshown: usize = (offset..grid.row_count().min(offset + count)).map(|r| grid.unshown_in(r, None)).sum();
    let mut out = json!({
        "columns": columns,
        "rows": rows,
        "row_count": grid.row_count(),
        "fetched_rows": grid.fetched_rows(),
        "truncated": grid.truncated(),
        "selected_cell": state.selected_cell().map(|(r, c)| json!({ "row": r, "column": grid.data_col(c) })),
        "editing": grid.is_editing(),
        "uncommitted_changes": changes.len(),
    });
    if unshown > 0 {
        out["values_not_shown"] = json!(jnana_query::not_shown_note(unshown));
    }
    out
}

/// The 1-based line and column of the 0-based character offset `at` in `sql`.
fn line_col(sql: &str, at: usize) -> Value {
    let before: Vec<char> = sql.chars().take(at).collect();
    let line = before.iter().filter(|c| **c == '\n').count() + 1;
    let col = before.iter().rev().take_while(|c| **c != '\n').count() + 1;
    json!({ "line": line, "col": col })
}

fn read_query(tab: &Entity<QueryTab>, args: &Value, cx: &App) -> Value {
    let t = tab.read(cx);
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let count = args.get("rows").and_then(Value::as_u64).unwrap_or(ROWS_SHOWN) as usize;
    let (receipts, shown) = t.output_receipts(cx);
    let pos = t.editor().read(cx).cursor_position();
    let controls = t.results_controls().read(cx);
    let q = controls.query();
    let filters: Vec<Value> = q
        .filters
        .iter()
        .map(|f| json!({ "column": f.column, "op": format!("{:?}", f.op), "value": f.value, "value2": f.value2 }))
        .collect();
    let edit = match controls.edit_availability(cx) {
        EditAvailability::Hidden => json!("hidden"),
        EditAvailability::Enabled => json!("enabled"),
        EditAvailability::Disabled(why) => json!({ "disabled": why }),
        EditAvailability::FromQuery(table) => json!({ "from_query": table }),
    };
    json!({
        "query": tab.entity_id().as_u64(),
        "title": t.title().to_string(),
        "connection": t.connection(cx).map(|c| c.to_string()),
        "table": t.table_target().map(|tt| format!("{}.{}", tt.schema(), tt.name())),
        "sql": t.sql(cx),
        "cursor": { "line": pos.line + 1, "col": pos.character + 1 },
        "statements": t.statement_count(),
        "cursor_statement": t.cursor_statement_number(),
        "running": t.is_running(),
        "waiting_for": t.waiting_for().map(|c| c.to_string()),
        "explaining": t.is_explaining(),
        "output": format!("{:?}", t.output_kind()),
        "output_hidden": t.is_output_hidden(),
        "raw": t.is_raw(),
        // Find in results, over the rows on screen.
        "find": {
            "open": controls.find_bar().read(cx).is_open(),
            "query": controls.find_bar().read(cx).query(cx),
            "label": t.front_results().and_then(|g| g.read(cx).delegate().find_matches().and_then(|m| m.label())),
            "current": t.front_results().and_then(|g| g.read(cx).delegate().find_current()).map(|(row, column)| json!({ "row": row, "column": column })),
        },
        "outputs": receipts.iter().map(|r| json!({
            "sql": r.sql,
            // Where the server says the error is, within the statement.
            "error_at": r.error.as_ref().and_then(|e| e.position).map(|at| line_col(&r.sql, at)),
            "statement": r.statement.map(|s| s + 1),
            "elapsed_ms": r.elapsed.as_secs_f64() * 1000.0,
            "body": r.body,
            "rows": r.rows,
            "affected": r.affected,
            // The rows of each further result set (a CALL).
            "more_results": r.more.iter().map(|g| g.read(cx).delegate().row_count()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "shown_output": (!receipts.is_empty()).then_some(shown),
        "messages": t.messages().iter().map(|m| json!({
            "tone": format!("{:?}", m.tone),
            "title": m.title,
            "body": m.body,
            "sql": m.sql,
            "note": m.note,
            "detail": m.detail.as_ref().map(|d| json!({ "title": d.title, "body": d.body })),
            "session_lost": m.session_lost,
        })).collect::<Vec<_>>(),
        "filters": { "filters": filters, "any": q.any, "sorts": q.sorts, "limit": q.limit, "table_sql": controls.table_sql(cx) },
        "edit": { "availability": edit, "on": controls.is_edit_mode() },
        // The tabs opened from Activity; "outputs" and "shown_output" stay
        // the latest run's, and "grid" is what is on screen.
        "opened": t.opened_summary().into_iter().map(|(name, from, kept, total, front)| json!({ "name": name, "from": from, "kept": kept, "rows": total, "front": front })).collect::<Vec<_>>(),
        "grid": t.front_results().map(|table| grid_json(&table, &controls.agent_pending_changes(cx), offset, count, cx)),
    })
}

fn text_format(name: &str) -> Result<TextFormat, String> {
    TextFormat::COPY_ORDER
        .into_iter()
        .find(|f| f.short_label().eq_ignore_ascii_case(name) || f.label().eq_ignore_ascii_case(name))
        .or(match name.to_ascii_lowercase().as_str() {
            "sql" | "insert" | "sql_insert" => Some(TextFormat::SqlInsert),
            "text" | "table" | "text_table" => Some(TextFormat::TextTable),
            "md" => Some(TextFormat::Markdown),
            _ => None,
        })
        .ok_or_else(|| format!("format {name}: use tsv, csv, json, markdown, sql or text"))
}

fn export_format(name: &str) -> Result<ExportFormat, String> {
    match name.to_ascii_lowercase().as_str() {
        "csv" => Ok(ExportFormat::Csv),
        "json" => Ok(ExportFormat::Json),
        "sql" | "insert" | "sql_insert" => Ok(ExportFormat::SqlInsert),
        other => Err(format!("format {other}: use csv, json or sql")),
    }
}

/// The shown rows as Copy and Export make them, with the table INSERTs name.
fn shown_rows(tab: &Entity<QueryTab>, table: &Entity<TableState<ResultsGrid>>, args: &Value, cx: &App) -> ResultRows {
    let t = tab.read(cx);
    let engine = t.connection(cx).and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.engine));
    let source = str_arg(args, "table").map(str::to_string).or_else(|| t.table_target().map(|tt| tt.name().to_string()));
    let rows = table.read(cx).delegate().export_rows();
    match engine {
        Some(engine) => rows.with_source(source, engine).written_in(t.literal_style(cx)),
        None => rows,
    }
}

pub(super) async fn grid_action(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let ws = workspace(t, cx)?;
    let tab = cx.update(|cx| resolve_query(args, &ws, cx))?;
    let action = required(args, "action")?.to_string();
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    // Edit mode's commands that need no grid of their own.
    match action.as_str() {
        // As the strip's buttons, without Production's question.
        "edit_commit" | "edit_rollback" => {
            // A Commit that sent nothing answers with the band's words.
            let held = cx.update(|cx| {
                controls.update(cx, |c, cx| {
                    if action == "edit_commit" {
                        c.commit_edits(cx);
                        c.commit_held(cx)
                    } else {
                        c.roll_back_edits(cx);
                        None
                    }
                })
            });
            if let Some(words) = held {
                return Err(words);
            }
            sleep(cx, Duration::from_millis(200)).await;
            return Ok(cx.update(|cx| read_query(&tab, args, cx)));
        }
        "edit_done" => {
            in_window(t, cx, |window, cx| controls.update(cx, |c, cx| c.done(window, cx)))?;
            return Ok(cx.update(|cx| read_query(&tab, args, cx)));
        }
        // As "Add row" under the rows.
        "add_row" => {
            if !cx.update(|cx| controls.read(cx).is_edit_mode()) {
                return Err("edit mode is off; edit_on first".into());
            }
            in_window(t, cx, |window, cx| controls.update(cx, |c, cx| c.add_row_and_type(window, cx)))?;
            return Ok(cx.update(|cx| read_query(&tab, args, cx)));
        }
        // As "Load more" (all: true, "Load all", which asks what it asks).
        "load_more" => {
            let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
            in_window(t, cx, |window, cx| controls.update(cx, |c, cx| c.press_load_more(all, window, cx)))?;
            sleep(cx, Duration::from_millis(100)).await;
            let started = Instant::now();
            while cx.update(|cx| tab.read(cx).is_paging(cx)) && started.elapsed() < Duration::from_millis(RUN_TIMEOUT_MS) {
                sleep(cx, Duration::from_millis(50)).await;
            }
            return Ok(cx.update(|cx| read_query(&tab, args, cx)));
        }
        // ⌘F with `text` typed into it; the matches are query_read's "find".
        "find" => {
            let text = args.get("text").and_then(Value::as_str).ok_or("\"text\" is required")?.to_string();
            in_window(t, cx, |window, cx| {
                controls.update(cx, |c, cx| {
                    c.open_find(window, cx);
                    c.find_bar().clone().update(cx, |f, cx| f.type_query(&text, window, cx));
                })
            })?;
            // Until the matches are counted.
            let started = Instant::now();
            loop {
                sleep(cx, Duration::from_millis(20)).await;
                let counted = cx.update(|cx| tab.read(cx).front_results().is_some_and(|g| g.read(cx).delegate().find_matches().is_some_and(|m| m.label().is_some())));
                if text.is_empty() || counted || started.elapsed() > Duration::from_millis(RUN_TIMEOUT_MS) {
                    break;
                }
            }
            return Ok(cx.update(|cx| read_query(&tab, args, cx)));
        }
        "edit_on" => {
            let availability = cx.update(|cx| controls.read(cx).edit_availability(cx));
            if availability != EditAvailability::Enabled {
                return Err(format!("edit mode is not available: {availability:?}"));
            }
            if !cx.update(|cx| controls.read(cx).is_edit_mode()) {
                in_window(t, cx, |window, cx| controls.update(cx, |c, cx| c.toggle_edit(window, cx)))?;
            }
            return Ok(cx.update(|cx| read_query(&tab, args, cx)));
        }
        // As "Clear all": no filter, no sort.
        "clear" => {
            in_window(t, cx, |window, cx| controls.update(cx, |c, cx| c.press_clear_all(window, cx)))?;
            sleep(cx, Duration::from_millis(100)).await;
            wait_done(&tab, Duration::from_millis(RUN_TIMEOUT_MS), cx).await;
            return Ok(cx.update(|cx| read_query(&tab, args, cx)));
        }
        "raw" => {
            let on = args.get("on").and_then(Value::as_bool);
            in_window(t, cx, |window, cx| {
                tab.update(cx, |q, cx| {
                    if on.is_none_or(|on| on != q.is_raw()) {
                        q.toggle_raw(window, cx);
                    }
                })
            })?;
            return Ok(cx.update(|cx| json!({ "raw": tab.read(cx).is_raw() })));
        }
        _ => {}
    }
    let table = cx.update(|cx| tab.read(cx).front_results()).ok_or("the tab shows no result with rows")?;
    match action.as_str() {
        "sort" | "filter" | "exclude" => {
            let (c, handler) = cx.update(|cx| {
                let grid = table.read(cx).delegate();
                Ok::<_, String>((column_of(grid, args.get("column"))?, grid.request_handler()))
            })?;
            let request = match action.as_str() {
                "sort" => match args.get("desc") {
                    Some(Value::Bool(desc)) => GridRequest::Sort(c, Some(*desc)),
                    Some(Value::Null) => GridRequest::Sort(c, None),
                    // As a header click: ascending, descending, none.
                    _ => GridRequest::CycleSort(c),
                },
                _ => GridRequest::FilterValue {
                    column: c,
                    value: args.get("value").and_then(|v| match v {
                        Value::Null => None,
                        Value::String(s) => Some(s.clone()),
                        other => Some(other.to_string()),
                    }),
                    exclude: action == "exclude",
                },
            };
            if let GridRequest::FilterValue { column, value: Some(value), .. } = &request
                && cx.update(|cx| table.read(cx).delegate().is_marker(*column, value))
            {
                return Err(format!("{value} stands for a value that could not be shown, so there is nothing to filter by"));
            }
            match handler {
                Some(handler) => in_window(t, cx, |window, cx| handler(request, window, cx))?,
                None => match request {
                    GridRequest::CycleSort(c) => cx.update(|cx| {
                        table.update(cx, |t, cx| {
                            t.delegate_mut().cycle_sort(c);
                            cx.notify();
                        })
                    }),
                    _ => return Err("this grid takes no sort or filter requests".into()),
                },
            }
            // A table tab runs its table query again.
            sleep(cx, Duration::from_millis(100)).await;
            wait_done(&tab, Duration::from_millis(RUN_TIMEOUT_MS), cx).await;
        }
        "hide" | "pin" | "unpin" => {
            cx.update(|cx| {
                let c = column_of(table.read(cx).delegate(), args.get("column"))?;
                table.update(cx, |t, cx| match action.as_str() {
                    "hide" => ResultsGrid::relayout(t, cx, |g| g.hide_column(c)),
                    pin => {
                        let want = pin == "pin";
                        if t.delegate().is_pinned(c) != want {
                            ResultsGrid::change_pins(t, cx, |g| g.toggle_pin(c));
                        }
                    }
                });
                Ok::<_, String>(())
            })?;
        }
        "show_all" => cx.update(|cx| table.update(cx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.show_all_columns()))),
        "unpin_all" => cx.update(|cx| table.update(cx, |t, cx| ResultsGrid::change_pins(t, cx, |g| g.unpin_all()))),
        "copy" => {
            let format = text_format(str_arg(args, "format").unwrap_or("tsv"))?;
            let header = args.get("header").and_then(Value::as_bool).unwrap_or(true);
            let (text, told) = cx.update(|cx| {
                let rows = shown_rows(&tab, &table, args, cx);
                let text = rows.render(format, &FormatOptions { header, ..FormatOptions::default() });
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                (text, rows.not_shown(format))
            });
            let shown: String = text.chars().take(COPY_SHOWN).collect();
            let mut out = json!({ "copied": text.len(), "format": format.short_label(), "text": shown, "cut": shown.len() < text.len() });
            if let Some(told) = told {
                out["values_not_shown"] = json!(told);
            }
            return Ok(out);
        }
        "export" => {
            let format = export_format(str_arg(args, "format").unwrap_or("csv"))?;
            let path = match str_arg(args, "path") {
                Some(p) => std::path::PathBuf::from(p),
                None => std::env::temp_dir().join(format!("jnana-export-{}.{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), format.extension())),
            };
            let rows = cx.update(|cx| shown_rows(&tab, &table, args, cx));
            let text = format.render(&rows);
            std::fs::write(&path, &text).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
            let mut out = json!({ "path": path.display().to_string(), "rows": rows.written(format.text_format()), "bytes": text.len() });
            if let Some(told) = rows.not_shown(format.text_format()) {
                out["values_not_shown"] = json!(told);
            }
            return Ok(out);
        }
        "edit_set" | "edit_null" => {
            cx.update(|cx| {
                table.update(cx, |t, cx| {
                    let row = args.get("row").and_then(Value::as_u64).ok_or("\"row\" (a shown row, from 0) is required")? as usize;
                    let grid = t.delegate();
                    if !grid.is_editing() {
                        return Err("edit mode is off; edit_on first".to_string());
                    }
                    let c = column_of(grid, args.get("column"))?;
                    let value = match (action.as_str(), args.get("value")) {
                        ("edit_null", _) | (_, Some(Value::Null)) => None,
                        (_, Some(Value::String(s))) => Some(s.clone()),
                        (_, Some(other)) => Some(other.to_string()),
                        (_, None) => return Err("\"value\" is required (null for NULL)".to_string()),
                    };
                    if !t.delegate_mut().set_cell_value(row, c, value) {
                        return Err(format!("row {row} can't be edited"));
                    }
                    cx.notify();
                    Ok(())
                })
            })?;
        }
        other => {
            return Err(format!(
                "action {other}: use sort, filter, exclude, hide, show_all, pin, unpin, unpin_all, copy, export, raw, \
                 edit_on, edit_set, edit_null, edit_commit, edit_rollback, edit_done, add_row, load_more, find or clear"
            ));
        }
    }
    Ok(cx.update(|cx| read_query(&tab, args, cx)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_named_as_the_menus_name_them() {
        assert_eq!(text_format("TSV"), Ok(TextFormat::Tsv));
        assert_eq!(text_format("csv"), Ok(TextFormat::Csv));
        assert_eq!(text_format("sql"), Ok(TextFormat::SqlInsert));
        assert_eq!(text_format("text"), Ok(TextFormat::TextTable));
        assert!(text_format("xml").is_err());
        assert_eq!(export_format("JSON"), Ok(ExportFormat::Json));
        assert!(export_format("tsv").is_err());
    }
}
