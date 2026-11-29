//! The ⌘K palette: tables of the active connection, then shell commands.
//!
//! The palette filters itself instead of letting `Command` do it, and hands
//! `Command` at most [`TABLE_CAP`] tables, so a schema with thousands of tables
//! opens and filters instantly.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    command::{Command, CommandGroup, CommandItem, CommandState},
    h_flex,
    kbd::Kbd,
};
use gpui_kit::{
    Action, App, AppContext as _, InteractiveElement as _, ParentElement as _,
    Styled as _, WeakEntity, Window, actions, div, rems,
};
use jnana_connections::Connections;
use jnana_db::{DbObject, ObjectKind, fmt};
use jnana_ui::actions::{
    ExplainAnalyze, ExplainStatement, NewConnection, NewTab, OpenPreferences, RunScript, RunStatement, ShowHistory, ToggleActivity,
    ToggleSidebar,
};
use jnana_ui::{actions::{QUERY_CONTEXT, key_binding}, icon_path};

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
/// is shown (and that `Route::Dispatch` / `Route::Tab` send).
fn commands() -> Vec<(&'static str, IconName, Route, Box<dyn Action>)> {
    vec![
        ("Run statement", IconName::Play, Route::Shell(ShellCommand::RunStatement), Box::new(RunStatement)),
        ("Run script", IconName::Play, Route::Shell(ShellCommand::RunScript), Box::new(RunScript)),
        ("Explain", IconName::FileText, Route::Tab, Box::new(ExplainStatement)),
        ("Explain analyze…", IconName::FileText, Route::Tab, Box::new(ExplainAnalyze)),
        ("New query tab", IconName::Plus, Route::Shell(ShellCommand::NewTab), Box::new(NewTab)),
        ("New connection…", IconName::Plus, Route::Shell(ShellCommand::NewConnection), Box::new(NewConnection)),
        ("Query history…", IconName::BookOpen, Route::Dispatch, Box::new(ShowHistory)),
        ("Preferences…", IconName::Settings, Route::Shell(ShellCommand::Preferences), Box::new(OpenPreferences)),
        ("Toggle sidebar", IconName::PanelLeft, Route::Shell(ShellCommand::ToggleSidebar), Box::new(ToggleSidebar)),
        ("Toggle activity", IconName::PanelBottom, Route::Shell(ShellCommand::ToggleActivity), Box::new(ToggleActivity)),
    ]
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

fn filter_commands(labels: &[&str], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    (0..labels.len()).filter(|&ix| q.is_empty() || labels[ix].to_lowercase().contains(&q)).collect()
}

/// What the palette shows for one query.
struct Matches {
    query: String,
    tables: Vec<usize>,
    total_tables: usize,
    commands: Vec<usize>,
}

impl Matches {
    fn tables_section(&self) -> Option<usize> {
        (!self.tables.is_empty()).then_some(0)
    }

    fn commands_section(&self) -> Option<usize> {
        (!self.commands.is_empty()).then_some(usize::from(!self.tables.is_empty()))
    }
}

fn table_meta(obj: &DbObject) -> String {
    match (obj.kind, obj.row_estimate) {
        (ObjectKind::Table, Some(n)) if n >= 0 => format!("{} rows", fmt::estimate(n)),
        (ObjectKind::Table, _) => String::new(),
        (kind, _) => kind.label().to_string(),
    }
}

/// Opens a preview tab for `obj` on the active connection.
fn open_table(workspace: &WeakEntity<Workspace>, obj: &DbObject, run: bool, window: &mut Window, cx: &mut App) {
    let conns = Connections::global(cx).read(cx);
    let Some(engine) = conns.active().and_then(|id| conns.profile(id)).map(|p| p.engine) else { return };
    let sql = jnana_db::preview_sql(engine, obj, PREVIEW_LIMIT);
    _ = workspace.update(cx, |ws, cx| ws.open_query(sql, run, window, cx));
}

fn mod_key() -> &'static str {
    if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" }
}

pub fn open_palette(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| CommandState::new(window, cx));
    let connections = Connections::global(cx).read(cx);
    let active = connections.active();
    // Copied once per opening, shared by every render of the dialog.
    let tables: Rc<Vec<DbObject>> =
        Rc::new(active.and_then(|id| connections.schema(id)).map(|s| s.objects.clone()).unwrap_or_default());
    let keys: Rc<Vec<String>> = Rc::new(table_keys(&tables));
    let command_labels: Rc<Vec<&'static str>> = Rc::new(commands().iter().map(|c| c.0).collect());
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
            .placeholder("Search tables and commands")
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
                    let icon = if obj.kind == ObjectKind::Table { "table" } else { "view" };
                    let row_label = label.clone();
                    CommandItem::new().label(label).child(move |_, cx| {
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(Icon::empty().path(icon_path(icon)).text_color(cx.theme().muted_foreground))
                            .child(div().flex_1().min_w_0().truncate().child(row_label.clone()))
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
                            .child(Icon::new(icon.clone()).text_color(cx.theme().muted_foreground))
                            .child(div().flex_1().child(label))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    // Run commands are bound in the query tab's context.
                                    .children(
                                        Kbd::binding_for_action(action.as_ref(), None, window).or_else(|| {
                                            Kbd::binding_for_action(action.as_ref(), Some(QUERY_CONTEXT), window)
                                        }),
                                    ),
                            )
                    })
                });
            command = command.group(CommandGroup::new().label("Commands").items(command_items));
        }

        // Enter opens the table's preview without running it; ⌘↵ opens and runs.
        let confirm = {
            let workspace = workspace.clone();
            let tables = tables.clone();
            let current = current.clone();
            Rc::new(move |path: IndexPath, run: bool, window: &mut Window, cx: &mut App| {
                if current.tables_section() == Some(path.section) {
                    let Some(&ix) = current.tables.get(path.row) else { return };
                    window.close_dialog(cx);
                    open_table(&workspace, &tables[ix], run, window, cx);
                } else if current.commands_section() == Some(path.section) {
                    let Some(&ix) = current.commands.get(path.row) else { return };
                    let Some((_, _, cmd, action)) = commands().into_iter().nth(ix) else { return };
                    window.close_dialog(cx);
                    match cmd {
                        Route::Shell(cmd) => _ = workspace.update(cx, |ws, cx| ws.run_command(cmd, window, cx)),
                        // Closing the dialog gave focus back, so this reaches the workspace.
                        Route::Dispatch => window.dispatch_action(action, cx),
                        Route::Tab => {
                            _ = workspace.update(cx, |ws, cx| ws.dispatch_to_tab(action.as_ref(), window, cx));
                        }
                    }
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
                    .child(format!("No tables or commands match “{}”.", state.query(cx).trim()))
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
        assert_eq!(filter_commands(&labels, "toggle"), vec![8, 9]);
        assert_eq!(filter_commands(&labels, "explain"), vec![2, 3]);
        let m = Matches { query: String::new(), tables: vec![], total_tables: 0, commands: vec![0] };
        assert_eq!((m.tables_section(), m.commands_section()), (None, Some(0)));
        let m = Matches { query: String::new(), tables: vec![1], total_tables: 1, commands: vec![0] };
        assert_eq!((m.tables_section(), m.commands_section()), (Some(0), Some(1)));
    }
}
