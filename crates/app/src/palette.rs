//! The ⌘K palette: tables of the active connection, its scripts (by file
//! name), shell commands, the pane commands, then the saved connections (picking one opens its tab, or
//! switches to it). Typing puts matching pane commands first.
//!
//! The palette filters itself instead of letting `Command` do it, and hands
//! `Command` at most [`TABLE_CAP`] tables, so a schema with thousands of tables
//! opens and filters instantly.

use jnana_ui::intent::Intent;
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
    Action, App, AppContext as _, InteractiveElement as _, ParentElement as _, SharedString,
    Styled as _, WeakEntity, Window, actions, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_ui::status::{ConnState, StatusMark};
use jnana_db::{DbObject, Engine, ObjectKind, fmt};
use gpui_kit::component::input::Search;
use jnana_ui::actions::{
    CloseTab, CopyResults, DockOutput, ExplainAnalyze, ExplainStatement, FindInResults, FormatSql, MaximizeOutput,
    NavigateBack, NavigateForward, NewConnection, NewTab, OpenPreferences, OpenScriptFile, OpenStatements,
    RefreshSidebar, RenameTab, SaveAll, RunScript, RunStatement, RunTableQuery, SaveScript, SaveScriptAs, ShowDatabaseView,
    ShowHistory, ShowScriptsView, PrevConnectionTab, NextConnectionTab, PrevQueryTab, NextQueryTab, ToggleActivity, ToggleDetails, ToggleEditMode, ToggleOutput, ToggleRawResults,
    ToggleSidebar,
};
use jnana_ui::{AppIcon, EngineBadge, OutputDock, PaneLayout, actions::{QUERY_CONTEXT, key_binding}};
use uuid::Uuid;

use crate::workspace::{ShellCommand, Workspace};

actions!(palette, [
    /// Open the highlighted table (its table tab runs its table query) or run the command.
    OpenAndRun,
]);

/// Key context of the GPUI Kit `Command` component.
const COMMAND_CONTEXT: &str = "Command";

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

/// One palette command: label, icon, how it runs, and the action whose
/// shortcut is shown (and that `Route::Dispatch` / `Route::Tab` send), with
/// the key context its binding lives in; `None` for a command with no binding.
struct PaletteCommand {
    label: SharedString,
    icon: AppIcon,
    route: Route,
    action: Option<Box<dyn Action>>,
    context: Option<&'static str>,
}

fn command(label: impl Into<SharedString>, icon: AppIcon, route: Route, action: Option<Box<dyn Action>>) -> PaletteCommand {
    PaletteCommand { label: label.into(), icon, route, action, context: None }
}

/// The "Commands" group. `connection` names the connection in front, whose
/// tabs Save all saves.
fn commands(connection: Option<&str>) -> Vec<PaletteCommand> {
    use ShellCommand as C;
    let save_all: SharedString = match connection {
        Some(name) => format!("Save all in {name}").into(),
        None => "Save all".into(),
    };
    vec![
        command("Run statement", AppIcon::Run, Route::Shell(C::RunStatement), Some(Box::new(RunStatement))),
        command("Run file", AppIcon::RunScript, Route::Shell(C::RunScript), Some(Box::new(RunScript))),
        // Opens the Statements dialog: pick one and Enter runs it.
        command("Run statement…", AppIcon::Run, Route::Tab, Some(Box::new(OpenStatements))),
        // Both produce a plan; the label says which one also runs the statement.
        command("Explain", AppIcon::Explain, Route::Tab, Some(Box::new(ExplainStatement))),
        command("Explain analyze…", AppIcon::Explain, Route::Tab, Some(Box::new(ExplainAnalyze))),
        // A table tab's read-only table query; nothing in a regular tab.
        command("Run table query", AppIcon::Run, Route::Tab, Some(Box::new(RunTableQuery))),
        command("Format SQL", AppIcon::Format, Route::Shell(C::FormatSql), Some(Box::new(FormatSql))),
        // The shown result: copy in the format last chosen, or view it as text.
        command("Copy results", AppIcon::Copy, Route::Tab, Some(Box::new(CopyResults))),
        command("Show raw results", AppIcon::RawText, Route::Tab, Some(Box::new(ToggleRawResults))),
        command("Find in results", AppIcon::Find, Route::Tab, Some(Box::new(FindInResults))),
        command("Edit rows", AppIcon::Query, Route::Tab, Some(Box::new(ToggleEditMode))),
        command("Toggle word wrap", AppIcon::WordWrap, Route::Shell(C::ToggleWordWrap), None),
        PaletteCommand { context: Some("Input"), ..command("Find in SQL", AppIcon::Find, Route::Shell(C::Find), Some(Box::new(Search))) },
        command("New query tab", AppIcon::Add, Route::Shell(C::NewTab), Some(Box::new(NewTab))),
        command("Open script…", AppIcon::Query, Route::Shell(C::OpenScriptFile), Some(Box::new(OpenScriptFile))),
        command("Save script", AppIcon::Query, Route::Shell(C::SaveScript), Some(Box::new(SaveScript))),
        command("Save script as…", AppIcon::Query, Route::Shell(C::SaveScriptAs), Some(Box::new(SaveScriptAs))),
        command(save_all, AppIcon::Query, Route::Shell(C::SaveAll), Some(Box::new(SaveAll))),
        command("Rename tab…", AppIcon::Query, Route::Shell(C::RenameTab), Some(Box::new(RenameTab))),
        command("Duplicate tab", AppIcon::Query, Route::Shell(C::DuplicateTab), None),
        command("Close query tab", AppIcon::Close, Route::Shell(C::CloseTab), Some(Box::new(CloseTab))),
        command("Previous connection tab", AppIcon::Back, Route::Shell(C::PrevConnectionTab), Some(Box::new(PrevConnectionTab))),
        command("Next connection tab", AppIcon::Forward, Route::Shell(C::NextConnectionTab), Some(Box::new(NextConnectionTab))),
        command("Previous query tab", AppIcon::Back, Route::Shell(C::PrevQueryTab), Some(Box::new(PrevQueryTab))),
        command("Next query tab", AppIcon::Forward, Route::Shell(C::NextQueryTab), Some(Box::new(NextQueryTab))),
        command("Back to previous tab", AppIcon::Back, Route::Shell(C::NavigateBack), Some(Box::new(NavigateBack))),
        command("Forward to next tab", AppIcon::Forward, Route::Shell(C::NavigateForward), Some(Box::new(NavigateForward))),
        command("New connection…", AppIcon::Add, Route::Shell(C::NewConnection), Some(Box::new(NewConnection))),
        command("Close connection…", AppIcon::Close, Route::Shell(C::CloseConnection), None),
        command("Query history…", AppIcon::History, Route::Dispatch, Some(Box::new(ShowHistory))),
        command("Preferences…", AppIcon::Preferences, Route::Shell(C::Preferences), Some(Box::new(OpenPreferences))),
    ]
}

/// The "Panes" group: every pane command with its shortcut. The dock
/// command names the side it moves the output panel to.
fn pane_commands(dock: OutputDock) -> Vec<PaletteCommand> {
    use ShellCommand as C;
    let dock_label = match dock {
        OutputDock::Bottom => "Dock output panel right",
        OutputDock::Right => "Dock output panel at the bottom",
    };
    vec![
        command("Toggle output panel", AppIcon::OutputPanel, Route::Shell(C::ToggleOutput), Some(Box::new(ToggleOutput))),
        command("Maximize output panel", AppIcon::Maximize, Route::Shell(C::MaximizeOutput), Some(Box::new(MaximizeOutput))),
        command(dock_label, AppIcon::DockRight, Route::Shell(C::DockOutput), Some(Box::new(DockOutput))),
        command("Toggle table details", AppIcon::Inspector, Route::Shell(C::ToggleDetails), Some(Box::new(ToggleDetails))),
        command("Toggle sidebar", AppIcon::Sidebar, Route::Shell(C::ToggleSidebar), Some(Box::new(ToggleSidebar))),
        command("Show Database view", AppIcon::Sidebar, Route::Shell(C::ShowDatabaseView), Some(Box::new(ShowDatabaseView))),
        command("Show Scripts view", AppIcon::Sidebar, Route::Shell(C::ShowScriptsView), Some(Box::new(ShowScriptsView))),
        command("Refresh sidebar", AppIcon::Sidebar, Route::Shell(C::RefreshSidebar), Some(Box::new(RefreshSidebar))),
        command("Toggle activity", AppIcon::Activity, Route::Shell(C::ToggleActivity), Some(Box::new(ToggleActivity))),
    ]
}

/// A saved connection as the palette lists it.
struct ConnectionEntry {
    id: Uuid,
    name: String,
    engine: Engine,
    /// Its state, in the window's words and shapes.
    state: ConnState,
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

/// The palette's groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Tables,
    Scripts,
    Panes,
    Commands,
    Connections,
}

/// What the palette shows for one query.
struct Matches {
    query: String,
    tables: Vec<usize>,
    total_tables: usize,
    scripts: Vec<usize>,
    panes: Vec<usize>,
    commands: Vec<usize>,
    connections: Vec<usize>,
}

impl Matches {
    /// The groups with matches, in the order they show: tables first while
    /// browsing; matching pane commands first once something is typed.
    fn groups(&self) -> Vec<Group> {
        let order = if self.query.trim().is_empty() {
            [Group::Tables, Group::Scripts, Group::Commands, Group::Panes, Group::Connections]
        } else {
            [Group::Panes, Group::Tables, Group::Scripts, Group::Commands, Group::Connections]
        };
        order.into_iter().filter(|g| !self.rows(*g).is_empty()).collect()
    }

    fn rows(&self, group: Group) -> &[usize] {
        match group {
            Group::Tables => &self.tables,
            Group::Scripts => &self.scripts,
            Group::Panes => &self.panes,
            Group::Commands => &self.commands,
            Group::Connections => &self.connections,
        }
    }

    /// The group shown as `section`.
    fn group_at(&self, section: usize) -> Option<Group> {
        self.groups().get(section).copied()
    }
}

fn table_meta(obj: &DbObject) -> String {
    match (obj.kind, obj.row_estimate) {
        (ObjectKind::Table, Some(n)) if n >= 0 => format!("{} rows", fmt::estimate(n)),
        (ObjectKind::Table, _) => String::new(),
        (kind, _) => kind.label().to_string(),
    }
}

/// Opens the table tab of `obj` on `connection`, the connection it was
/// listed from (or brings it forward); a new one runs its table query.
fn open_table(workspace: &WeakEntity<Workspace>, connection: Uuid, obj: &DbObject, window: &mut Window, cx: &mut App) {
    let (schema, name) = (obj.schema.clone().into(), obj.name.clone().into());
    _ = workspace.update(cx, |ws, cx| ws.handle_intent(&Intent::OpenTable { connection, schema, name }, window, cx));
}

/// Opens the palette. `open` lists the connections that have a tab; the
/// workspace passes them in because it calls this while it is being updated.
pub fn open_palette(workspace: WeakEntity<Workspace>, open: Vec<Uuid>, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| CommandState::new(window, cx));
    let connections = ConnectionRegistry::global(cx).read(cx);
    let active = connections.active();
    // Copied once per opening, shared by every render of the dialog.
    let objects = active
        .and_then(|id| jnana_connections::SchemaCatalog::global(cx).read(cx).snapshot(id))
        .map(|s| s.objects.clone())
        .unwrap_or_default();
    let saved: Rc<Vec<ConnectionEntry>> = Rc::new(
        connections
            .profiles()
            .iter()
            .map(|p| ConnectionEntry {
                id: p.id,
                name: p.display_name(),
                engine: p.engine,
                state: crate::session::state_of(connections, p.id),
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
    // The front connection's scripts, by file name.
    let script_paths: Rc<Vec<std::path::PathBuf>> =
        Rc::new(active.map(|id| crate::scripts::script_files(id, cx)).unwrap_or_default());
    let script_keys: Rc<Vec<String>> = Rc::new(
        script_paths
            .iter()
            .map(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default())
            .collect(),
    );
    let active_name: Option<String> =
        active.and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()));
    let tables: Rc<Vec<DbObject>> = Rc::new(objects);
    let keys: Rc<Vec<String>> = Rc::new(table_keys(&tables));
    let command_list = move || commands(active_name.as_deref());
    let command_labels: Rc<Vec<SharedString>> = Rc::new(command_list().iter().map(|c| c.label.clone()).collect());
    let dock = PaneLayout::global(cx).output_dock();
    let pane_labels: Rc<Vec<SharedString>> = Rc::new(pane_commands(dock).iter().map(|c| c.label.clone()).collect());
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
                        scripts: filter_tables(&script_keys, &query, TABLE_CAP).0,
                        panes: filter_commands(&pane_labels, &query),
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
            .placeholder("Search tables, scripts, commands and connections")
            .max_h(rems(25.))
            .on_query(|_, window, _| window.refresh());

        let tables_group = |command: Command| {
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
            command.group(CommandGroup::new().label("Tables").items(items))
        };
        let connections_group = |command: Command| {
            let items = current.connections.iter().map(|&ix| {
                let entry = &saved[ix];
                let (name, engine, state, open) = (entry.name.clone(), entry.engine, entry.state.clone(), entry.open);
                CommandItem::new().label(entry.name.clone()).child(move |_, cx| {
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(StatusMark::new(state.clone()))
                        .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                        .when(open, |row| {
                            row.child(div().text_xs().text_color(cx.theme().muted_foreground).child("open"))
                        })
                        .child(EngineBadge::new(engine).short())
                })
            });
            command.group(CommandGroup::new().label("Connections").items(items))
        };
        let scripts_group = |command: Command| {
            let items = current.scripts.iter().map(|&ix| {
                let path = &script_paths[ix];
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let folder = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let row_name = name.clone();
                CommandItem::new().label(name).child(move |_, cx| {
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(Icon::new(AppIcon::Scripts).text_color(cx.theme().muted_foreground))
                        .child(div().flex_1().min_w_0().truncate().child(row_name.clone()))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(folder.clone()))
                })
            });
            command.group(CommandGroup::new().label("Scripts").items(items))
        };
        let command_group = |command: Command, label: &'static str, all: Vec<PaletteCommand>, rows: &[usize]| {
            let items = all.into_iter().enumerate().filter(|(ix, _)| rows.contains(ix)).map(|(_, entry)| {
                let PaletteCommand { label, icon, action, context, .. } = entry;
                CommandItem::new().label(label.clone()).child(move |window, cx| {
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(Icon::new(icon).text_color(cx.theme().muted_foreground))
                        .child(div().flex_1().child(label.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                // Run commands are bound in the query tab's context.
                                .children(action.as_ref().and_then(|action| {
                                    Kbd::binding_for_action(action.as_ref(), context, window)
                                        .or_else(|| Kbd::binding_for_action(action.as_ref(), None, window))
                                        .or_else(|| Kbd::binding_for_action(action.as_ref(), Some(QUERY_CONTEXT), window))
                                })),
                        )
                })
            });
            command.group(CommandGroup::new().label(label).items(items))
        };
        for group in current.groups() {
            command = match group {
                Group::Tables => tables_group(command),
                Group::Scripts => scripts_group(command),
                Group::Panes => command_group(command, "Panes", pane_commands(dock), &current.panes),
                Group::Commands => command_group(command, "Commands", command_list(), &current.commands),
                Group::Connections => connections_group(command),
            };
        }

        // Enter (and ⌘↵) open the table's table tab, or run the command.
        let confirm = {
            let workspace = workspace.clone();
            let tables = tables.clone();
            let saved = saved.clone();
            let current = current.clone();
            let script_paths = script_paths.clone();
            let command_list = command_list.clone();
            Rc::new(move |path: IndexPath, _run: bool, window: &mut Window, cx: &mut App| {
                let Some(group) = current.group_at(path.section) else { return };
                let Some(&ix) = current.rows(group).get(path.row) else { return };
                match group {
                    Group::Tables => {
                        let Some(connection) = active else { return };
                        window.close_dialog(cx);
                        // Enter and ⌘↵ alike: a table opens in its table tab.
                        open_table(&workspace, connection, &tables[ix], window, cx);
                    }
                    Group::Scripts => {
                        let Some(connection) = active else { return };
                        let path = script_paths[ix].clone();
                        window.close_dialog(cx);
                        let intent = Intent::OpenFile { path, connection: Some(connection) };
                        _ = workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx));
                    }
                    Group::Panes | Group::Commands => {
                        let all = if group == Group::Panes { pane_commands(dock) } else { command_list() };
                        let Some(entry) = all.into_iter().nth(ix) else { return };
                        window.close_dialog(cx);
                        match (entry.route, entry.action) {
                            (Route::Shell(cmd), _) => _ = workspace.update(cx, |ws, cx| ws.run_command(cmd, window, cx)),
                            // Closing the dialog gave focus back, so this reaches the workspace.
                            (Route::Dispatch, Some(action)) => window.dispatch_action(action, cx),
                            (Route::Tab, Some(action)) => {
                                _ = workspace.update(cx, |ws, cx| ws.dispatch_to_tab(action.as_ref(), window, cx));
                            }
                            (_, None) => {}
                        }
                    }
                    Group::Connections => {
                        let id = saved[ix].id;
                        window.close_dialog(cx);
                        _ = workspace.update(cx, |ws, cx| ws.handle_intent(&Intent::OpenConnection(id), window, cx));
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
                    .child(format!("No tables, scripts, commands or connections match “{}”.", state.query(cx).trim()))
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
    fn commands_filter_and_groups() {
        let labels: Vec<String> = commands(None).iter().map(|c| c.label.to_string()).collect();
        assert_eq!(filter_commands(&labels, "explain"), vec![3, 4]);
        let panes: Vec<String> = pane_commands(OutputDock::Bottom).iter().map(|c| c.label.to_string()).collect();
        assert_eq!(filter_commands(&panes, "toggle"), vec![0, 3, 4, 8]);
        assert_eq!(panes[2], "Dock output panel right");
        assert_eq!(pane_commands(OutputDock::Right)[2].label, "Dock output panel at the bottom");
        let matches = |query: &str, tables: Vec<usize>, panes: Vec<usize>, commands: Vec<usize>, connections: Vec<usize>| Matches {
            query: query.into(),
            total_tables: tables.len(),
            tables,
            scripts: vec![],
            panes,
            commands,
            connections,
        };
        let m = matches("", vec![], vec![], vec![0], vec![]);
        assert_eq!(m.groups(), vec![Group::Commands]);
        let m = matches("", vec![1], vec![0], vec![0], vec![0]);
        assert_eq!(m.groups(), vec![Group::Tables, Group::Commands, Group::Panes, Group::Connections]);
        assert_eq!(m.group_at(2), Some(Group::Panes));
        // Typing puts matching pane commands first.
        let m = matches("panel", vec![1], vec![0, 1], vec![], vec![]);
        assert_eq!(m.groups(), vec![Group::Panes, Group::Tables]);
        assert_eq!(m.rows(Group::Panes), &[0, 1]);
        assert_eq!(m.group_at(5), None);
    }

    #[test]
    fn every_pane_command_has_a_shortcut_and_a_route() {
        for entry in pane_commands(OutputDock::Bottom) {
            assert!(entry.action.is_some(), "{} has no shortcut", entry.label);
            assert!(matches!(entry.route, Route::Shell(_)), "{}", entry.label);
        }
    }

    #[test]
    fn palette_offers_new_and_saved_connections() {
        let labels: Vec<String> = commands(None).iter().map(|c| c.label.to_string()).collect();
        assert!(labels.iter().any(|l| l == "New connection…"));
        let named: Vec<String> = commands(Some("nfs-prod")).iter().map(|c| c.label.to_string()).collect();
        assert!(named.iter().any(|l| l == "Save all in nfs-prod"), "Save all names the connection it saves");
        let entry = |name: &str, engine| ConnectionEntry {
            id: Uuid::new_v4(),
            name: name.into(),
            engine,
            state: ConnState::Idle,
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
