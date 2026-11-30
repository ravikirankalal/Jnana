//! The ⌘K palette: tables of the active connection, shell commands, then the
//! saved connections (picking one opens its tab, or switches to it).
//!
//! The palette filters itself instead of letting `Command` do it, and hands
//! `Command` at most [`TABLE_CAP`] tables, so a schema with thousands of tables
//! opens and filters instantly.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    command::{Command, CommandGroup, CommandItem, CommandState},
    h_flex,
    kbd::Kbd,
};
use gpui_kit::{
    Action, App, AppContext as _, InteractiveElement as _, ParentElement as _,
    Styled as _, WeakEntity, Window, actions, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ConnStatus, Connections, StatusIndicator};
use jnana_db::{DbObject, Engine, ObjectKind, fmt};
use jnana_ui::actions::{
    CloseTab, ExplainAnalyze, ExplainStatement, NewConnection, NewTab, OpenPreferences, RunScript, RunStatement, ShowHistory,
    ToggleActivity, ToggleSidebar,
};
use jnana_ui::{AppIcon, EngineBadge, actions::{QUERY_CONTEXT, key_binding}};
use uuid::Uuid;

use crate::workspace::{ShellCommand, Workspace};

actions!(palette, [
    /// Open the highlighted table and run its preview at once.
    OpenAndRun,
]);

/// Key context of the GPUI Kit `Command` component.
const COMMAND_CONTEXT: &str = "Command";

/// Rows a table preview fetches, the same as the explorer's preview.
const PREVIEW_LIMIT: usize = 100;

/// Most tables handed to `Command` at once.
const TABLE_CAP: usize = 200;

/// Registers the palette's key bindings. Call once at startup. ⌘↵ inside the
/// palette opens and runs; it outranks the global Run statement binding
/// because it is bound in the palette's own key context.
pub fn init(cx: &mut App) {
    let binding = key_binding("secondary-enter", Box::new(OpenAndRun), Some(COMMAND_CONTEXT), cx);
    cx.bind_keys([binding]);
}

/// How a palette command runs.
enum Route {
    /// A workspace command.
    Shell(ShellCommand),
    /// Dispatch the action from the focused element (focus is back where the
    /// palette was opened); for actions the workspace root handles.
    Dispatch,
    /// Dispatch the action to the active query tab.
    Tab,
}

/// Palette commands: label, icon, how it runs, and the action whose shortcut
/// is shown (and that `Route::Dispatch` / `Route::Tab` send); `None` for a
/// command with no binding.
fn commands() -> Vec<(&'static str, AppIcon, Route, Option<Box<dyn Action>>)> {
    vec![
        ("Run statement", AppIcon::Run, Route::Shell(ShellCommand::RunStatement), Some(Box::new(RunStatement))),
        ("Run script", AppIcon::RunScript, Route::Shell(ShellCommand::RunScript), Some(Box::new(RunScript))),
        // Both produce a plan; the label says which one also runs the statement.
        ("Explain", AppIcon::Explain, Route::Tab, Some(Box::new(ExplainStatement))),
        ("Explain analyze…", AppIcon::Explain, Route::Tab, Some(Box::new(ExplainAnalyze))),
        ("New query tab", AppIcon::Add, Route::Shell(ShellCommand::NewTab), Some(Box::new(NewTab))),
        ("Close query tab", AppIcon::Close, Route::Shell(ShellCommand::CloseTab), Some(Box::new(CloseTab))),
        ("New connection…", AppIcon::Add, Route::Shell(ShellCommand::NewConnection), Some(Box::new(NewConnection))),
        ("Close connection…", AppIcon::Close, Route::Shell(ShellCommand::CloseConnection), None),
        ("Query history…", AppIcon::History, Route::Dispatch, Some(Box::new(ShowHistory))),
        ("Preferences…", AppIcon::Preferences, Route::Shell(ShellCommand::Preferences), Some(Box::new(OpenPreferences))),
        ("Toggle sidebar", AppIcon::Sidebar, Route::Shell(ShellCommand::ToggleSidebar), Some(Box::new(ToggleSidebar))),
        ("Toggle activity", AppIcon::Activity, Route::Shell(ShellCommand::ToggleActivity), Some(Box::new(ToggleActivity))),
    ]
}

/// A saved connection as the palette lists it.
struct ConnectionEntry {
    id: Uuid,
    name: String,
    engine: Engine,
    status: ConnStatus,
    lost: bool,
    /// It has a tab already: picking it switches to it.
    open: bool,
}

impl ConnectionEntry {
    /// What a search matches: the name, the engine, and "connection".
    fn key(&self) -> String {
        format!("{} {} connection", self.name, self.engine.label())
    }
}

/// Lowercased search keys, built once per opening: `schema.name` per table.
fn table_keys(tables: &[DbObject]) -> Vec<String> {
    tables.iter().map(|t| format!("{}.{}", t.schema, t.name).to_lowercase()).collect()
}

/// The first `cap` tables whose key contains `query` (case-insensitive), in
/// snapshot order, and how many match in total.
fn filter_tables(keys: &[String], query: &str, cap: usize) -> (Vec<usize>, usize) {
    let q = query.trim().to_lowercase();
    let mut shown = Vec::with_capacity(cap.min(keys.len()));
    let mut total = 0;
    for (ix, key) in keys.iter().enumerate() {
        if q.is_empty() || key.contains(&q) {
            total += 1;
            if shown.len() < cap {
                shown.push(ix);
            }
        }
    }
    (shown, total)
}

fn filter_commands(labels: &[impl AsRef<str>], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    (0..labels.len()).filter(|&ix| q.is_empty() || labels[ix].as_ref().to_lowercase().contains(&q)).collect()
}

/// What the palette shows for one query.
struct Matches {
    query: String,
    tables: Vec<usize>,
    total_tables: usize,
    commands: Vec<usize>,
    connections: Vec<usize>,
}

impl Matches {
    fn tables_section(&self) -> Option<usize> {
        (!self.tables.is_empty()).then_some(0)
    }

    fn commands_section(&self) -> Option<usize> {
        (!self.commands.is_empty()).then_some(usize::from(!self.tables.is_empty()))
    }

    fn connections_section(&self) -> Option<usize> {
        (!self.connections.is_empty())
            .then_some(usize::from(!self.tables.is_empty()) + usize::from(!self.commands.is_empty()))
    }
}

fn table_meta(obj: &DbObject) -> String {
    match (obj.kind, obj.row_estimate) {
        (ObjectKind::Table, Some(n)) if n >= 0 => format!("{} rows", fmt::estimate(n)),
        (ObjectKind::Table, _) => String::new(),
        (kind, _) => kind.label().to_string(),
    }
}

/// Opens a preview tab for `obj` on `connection`, the connection it was listed from.
fn open_table(
    workspace: &WeakEntity<Workspace>,
    connection: Uuid,
    obj: &DbObject,
    run: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(engine) = Connections::global(cx).read(cx).profile(connection).map(|p| p.engine) else { return };
    let sql = jnana_db::preview_sql(engine, obj, PREVIEW_LIMIT);
    _ = workspace.update(cx, |ws, cx| ws.open_sql_on(connection, sql, run, window, cx));
}

fn mod_key() -> &'static str {
    if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" }
}

/// Opens the palette. `open` lists the connections that have a tab; the
/// workspace passes them in because it calls this while it is being updated.
pub fn open_palette(workspace: WeakEntity<Workspace>, open: Vec<Uuid>, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| CommandState::new(window, cx));
    let connections = Connections::global(cx).read(cx);
    let active = connections.active();
    // Copied once per opening, shared by every render of the dialog.
    let objects = active.and_then(|id| connections.schema(id)).map(|s| s.objects.clone()).unwrap_or_default();
    let saved: Rc<Vec<ConnectionEntry>> = Rc::new(
        connections
            .profiles()
            .iter()
            .map(|p| ConnectionEntry {
                id: p.id,
                name: p.display_name(),
                engine: p.engine,
                status: connections.status(p.id),
                lost: connections.is_lost(p.id),
                open: open.contains(&p.id),
            })
            .collect(),
    );
    // Favorites first, in the order they were added, so they rank first among
    // matches. After the last read of `connections`, which borrows `cx`.
    let (objects, favorites) = match active {
        Some(id) => jnana_explorer::favorites_first(id, objects, cx),
        None => (objects, 0),
    };
    let tables: Rc<Vec<DbObject>> = Rc::new(objects);
    let keys: Rc<Vec<String>> = Rc::new(table_keys(&tables));
    let command_labels: Rc<Vec<&'static str>> = Rc::new(commands().iter().map(|c| c.0).collect());
    let connection_keys: Rc<Vec<String>> = Rc::new(saved.iter().map(ConnectionEntry::key).collect());
    let matches: Rc<RefCell<Option<Rc<Matches>>>> = Rc::default();
    let width = rems(38.75).to_pixels(window.rem_size());
    let focus_state = state.clone();
    let first = std::cell::Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus_state.update(cx, |state, cx| state.focus(window, cx));
        }
        // Filter only when the query changed, not on every render.
        let query = state.read(cx).query(cx).to_string();
        let current = {
            let mut cache = matches.borrow_mut();
            match cache.as_ref() {
                Some(m) if m.query == query => m.clone(),
                _ => {
                    let (shown, total_tables) = filter_tables(&keys, &query, TABLE_CAP);
                    let m = Rc::new(Matches {
                        commands: filter_commands(&command_labels, &query),
                        connections: filter_commands(&connection_keys, &query),
                        query,
                        tables: shown,
                        total_tables,
                    });
                    *cache = Some(m.clone());
                    m
                }
            }
        };

        let mut command = Command::new(&state)
            .bordered(false)
            .filterable(false)
            .placeholder("Search tables, commands and connections")
            .max_h(rems(25.))
            .on_query(|_, window, _| window.refresh());

        if current.tables_section().is_some() {
            let mut items: Vec<CommandItem> = current
                .tables
                .iter()
                .map(|&ix| {
                    let obj = &tables[ix];
                    let meta = table_meta(obj);
                    let label = format!("{}.{}", obj.schema, obj.name);
                    let icon = AppIcon::for_object(obj.kind);
                    let favorite = ix < favorites;
                    let row_label = label.clone();
                    CommandItem::new().label(label).child(move |_, cx| {
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(Icon::new(icon).text_color(cx.theme().muted_foreground))
                            .child(div().flex_1().min_w_0().truncate().child(row_label.clone()))
                            .when(favorite, |this| {
                                this.child(Icon::new(AppIcon::Favorited).xsmall().text_color(cx.theme().muted_foreground))
                            })
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(meta.clone()))
                    })
                })
                .collect();
            if current.total_tables > current.tables.len() {
                let note = format!("Showing {} of {} — keep typing to narrow", current.tables.len(), current.total_tables);
                items.push(CommandItem::new().label(note.clone()).disabled(true).child(move |_, cx| {
                    div().text_xs().text_color(cx.theme().muted_foreground).child(note.clone())
                }));
            }
            command = command.group(CommandGroup::new().label("Tables").items(items));
        }
        if current.commands_section().is_some() {
            let all = commands();
            let command_items = all
                .into_iter()
                .enumerate()
                .filter(|(ix, _)| current.commands.contains(ix))
                .map(|(_, (label, icon, _, action))| {
                    CommandItem::new().label(label).child(move |window, cx| {
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(Icon::new(icon).text_color(cx.theme().muted_foreground))
                            .child(div().flex_1().child(label))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    // Run commands are bound in the query tab's context.
                                    .children(action.as_ref().and_then(|action| {
                                        Kbd::binding_for_action(action.as_ref(), None, window).or_else(|| {
                                            Kbd::binding_for_action(action.as_ref(), Some(QUERY_CONTEXT), window)
                                        })
                                    })),
                            )
                    })
                });
            command = command.group(CommandGroup::new().label("Commands").items(command_items));
        }
        if current.connections_section().is_some() {
            let items = current.connections.iter().map(|&ix| {
                let entry = &saved[ix];
                let (name, engine, status, lost, open) =
                    (entry.name.clone(), entry.engine, entry.status.clone(), entry.lost, entry.open);
                CommandItem::new().label(entry.name.clone()).child(move |_, cx| {
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(StatusIndicator::new(status.clone()).lost(lost))
                        .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                        .when(open, |row| {
                            row.child(div().text_xs().text_color(cx.theme().muted_foreground).child("open"))
                        })
                        .child(EngineBadge::new(engine).short())
                })
            });
            command = command.group(CommandGroup::new().label("Connections").items(items));
        }

        // Enter opens the table's preview without running it; ⌘↵ opens and runs.
        let confirm = {
            let workspace = workspace.clone();
            let tables = tables.clone();
            let saved = saved.clone();
            let current = current.clone();
            Rc::new(move |path: IndexPath, run: bool, window: &mut Window, cx: &mut App| {
                if current.tables_section() == Some(path.section) {
                    let Some(&ix) = current.tables.get(path.row) else { return };
                    let Some(connection) = active else { return };
                    window.close_dialog(cx);
                    open_table(&workspace, connection, &tables[ix], run, window, cx);
                } else if current.commands_section() == Some(path.section) {
                    let Some(&ix) = current.commands.get(path.row) else { return };
                    let Some((_, _, cmd, action)) = commands().into_iter().nth(ix) else { return };
                    window.close_dialog(cx);
                    match (cmd, action) {
                        (Route::Shell(cmd), _) => _ = workspace.update(cx, |ws, cx| ws.run_command(cmd, window, cx)),
                        // Closing the dialog gave focus back, so this reaches the workspace.
                        (Route::Dispatch, Some(action)) => window.dispatch_action(action, cx),
                        (Route::Tab, Some(action)) => {
                            _ = workspace.update(cx, |ws, cx| ws.dispatch_to_tab(action.as_ref(), window, cx));
                        }
                        (_, None) => {}
                    }
                } else if current.connections_section() == Some(path.section) {
                    let Some(id) = current.connections.get(path.row).map(|&ix| saved[ix].id) else { return };
                    window.close_dialog(cx);
                    _ = workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx));
                }
            })
        };
        let on_enter = confirm.clone();
        command = command
            .on_confirm(move |path, window, cx| on_enter(path, false, window, cx))
            .empty(|state, _, cx| {
                div()
                    .py_6()
                    .w_full()
                    .flex()
                    .justify_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("No tables, commands or connections match “{}”.", state.query(cx).trim()))
            })
            .footer(|_, _, cx| {
                h_flex()
                    .gap_4()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("↑↓ to move")
                    .child("↵ to open")
                    .child(format!("{}↵ to open and run", mod_key()))
                    .child(div().flex_1())
                    .child(
                        Button::new("palette-close")
                            .ghost()
                            .xsmall()
                            .label("Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
            });
        let run_state = state.clone();
        let on_run = confirm.clone();
        let body = div()
            .on_action(move |_: &OpenAndRun, window, cx| {
                if let Some(path) = run_state.read(cx).selected_index() {
                    on_run(path, true, window, cx);
                }
            })
            .child(command);
        dialog.w(width).p_0().close_button(false).child(body)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(schema: &str, name: &str) -> DbObject {
        DbObject { schema: schema.into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None }
    }

    #[test]
    fn filters_case_insensitively_on_qualified_name() {
        let tables = vec![obj("public", "Orders"), obj("audit", "log"), obj("public", "order_items")];
        let keys = table_keys(&tables);
        assert_eq!(filter_tables(&keys, " ORDER", 10), (vec![0, 2], 2));
        assert_eq!(filter_tables(&keys, "audit.", 10), (vec![1], 1));
        assert_eq!(filter_tables(&keys, "", 10), (vec![0, 1, 2], 3));
        assert_eq!(filter_tables(&keys, "nope", 10), (vec![], 0));
    }

    #[test]
    fn caps_twenty_thousand_tables_quickly() {
        let tables: Vec<_> = (0..20_000).map(|i| obj(&format!("s{}", i % 40), &format!("table_{i}"))).collect();
        let keys = table_keys(&tables);
        let started = std::time::Instant::now();
        let (shown, total) = filter_tables(&keys, "", TABLE_CAP);
        assert_eq!((shown.len(), total), (TABLE_CAP, 20_000));
        let (shown, total) = filter_tables(&keys, "TABLE_1", TABLE_CAP);
        assert_eq!(shown.len(), TABLE_CAP);
        assert_eq!(total, 1 + 10 + 100 + 1000 + 10_000);
        let (shown, total) = filter_tables(&keys, "table_19999", TABLE_CAP);
        assert_eq!((shown, total), (vec![19_999], 1));
        assert!(started.elapsed().as_millis() < 200, "took {:?}", started.elapsed());
    }

    #[test]
    fn commands_filter_and_sections() {
        let labels: Vec<&str> = commands().iter().map(|c| c.0).collect();
        assert_eq!(filter_commands(&labels, "toggle"), vec![10, 11]);
        assert_eq!(filter_commands(&labels, "explain"), vec![2, 3]);
        let matches = |tables: Vec<usize>, commands: Vec<usize>, connections: Vec<usize>| Matches {
            query: String::new(),
            total_tables: tables.len(),
            tables,
            commands,
            connections,
        };
        let m = matches(vec![], vec![0], vec![]);
        assert_eq!((m.tables_section(), m.commands_section(), m.connections_section()), (None, Some(0), None));
        let m = matches(vec![1], vec![0], vec![]);
        assert_eq!((m.tables_section(), m.commands_section()), (Some(0), Some(1)));
        let m = matches(vec![1], vec![0], vec![0]);
        assert_eq!(m.connections_section(), Some(2));
        let m = matches(vec![], vec![], vec![0]);
        assert_eq!(m.connections_section(), Some(0));
    }

    #[test]
    fn palette_offers_new_and_saved_connections() {
        let labels: Vec<&str> = commands().iter().map(|c| c.0).collect();
        assert!(labels.contains(&"New connection…"));
        let entry = |name: &str, engine| ConnectionEntry {
            id: Uuid::new_v4(),
            name: name.into(),
            engine,
            status: ConnStatus::Idle,
            lost: false,
            open: false,
        };
        let keys: Vec<String> =
            [entry("shop", Engine::Postgres), entry("hr", Engine::Oracle)].iter().map(ConnectionEntry::key).collect();
        // Typing "connection" lists every saved one; a name or engine narrows.
        assert_eq!(filter_commands(&keys, "connection"), vec![0, 1]);
        assert_eq!(filter_commands(&keys, "oracle"), vec![1]);
        assert_eq!(filter_commands(&keys, "SHOP"), vec![0]);
    }
}
