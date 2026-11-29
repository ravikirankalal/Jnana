//! The ⌘K palette: tables of the active connection, then shell commands.

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, WindowExt as _,
    command::{Command, CommandGroup, CommandItem, CommandState},
    h_flex, kbd::Kbd,
};
use gpui_kit::component::{button::{Button, ButtonVariants as _}, Sizable as _, IndexPath};
use gpui_kit::{
    Action, App, AppContext as _, Global, InteractiveElement as _, KeyBinding, ParentElement as _,
    Styled as _, WeakEntity, Window, actions, div, rems,
};
use jnana_connections::Connections;
use jnana_db::{DbObject, ObjectKind, fmt};
use jnana_ui::actions::{
    NewConnection, NewTab, OpenPreferences, RunScript, RunStatement, ToggleActivity, ToggleSidebar,
};
use jnana_ui::icon_path;

use crate::workspace::{ShellCommand, Workspace};

actions!(palette, [
    /// Open the highlighted table and run its preview at once.
    OpenAndRun,
]);

/// Rows a table preview fetches, the same as the explorer's preview.
const PREVIEW_LIMIT: usize = 100;

struct KeysBound;
impl Global for KeysBound {}

/// ⌘↵ inside the palette opens and runs; it outranks the global Run statement
/// binding because it is bound in the palette's own key context.
fn bind_keys_once(cx: &mut App) {
    if !cx.has_global::<KeysBound>() {
        cx.set_global(KeysBound);
        cx.bind_keys([KeyBinding::new("secondary-enter", OpenAndRun, Some("Command"))]);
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

fn commands() -> Vec<(&'static str, IconName, ShellCommand, Box<dyn Action>)> {
    vec![
        ("Run statement", IconName::Play, ShellCommand::RunStatement, Box::new(RunStatement)),
        ("Run script", IconName::Play, ShellCommand::RunScript, Box::new(RunScript)),
        ("New query tab", IconName::Plus, ShellCommand::NewTab, Box::new(NewTab)),
        ("New connection…", IconName::Plus, ShellCommand::NewConnection, Box::new(NewConnection)),
        ("Preferences…", IconName::Settings, ShellCommand::Preferences, Box::new(OpenPreferences)),
        ("Toggle sidebar", IconName::PanelLeft, ShellCommand::ToggleSidebar, Box::new(ToggleSidebar)),
        ("Toggle activity", IconName::PanelBottom, ShellCommand::ToggleActivity, Box::new(ToggleActivity)),
    ]
}

pub fn open_palette(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    bind_keys_once(cx);
    let state = cx.new(|cx| CommandState::new(window, cx));
    let connections = Connections::global(cx).read(cx);
    let active = connections.active();
    // Copied once per opening, shared by every render of the dialog.
    let tables: std::rc::Rc<Vec<DbObject>> = std::rc::Rc::new(
        active.and_then(|id| connections.schema(id)).map(|s| s.objects.clone()).unwrap_or_default(),
    );
    let width = rems(38.75).to_pixels(window.rem_size());
    let focus_state = state.clone();
    let first = std::cell::Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus_state.update(cx, |state, cx| state.focus(window, cx));
        }
        let mut command = Command::new(&state)
            .bordered(false)
            .placeholder("Search tables and commands")
            .max_h(rems(25.));
        let has_tables = !tables.is_empty();
        if has_tables {
            let items = tables.iter().map(|obj| {
                let meta = match (obj.kind, obj.row_estimate) {
                    (ObjectKind::Table, Some(n)) if n >= 0 => format!("{} rows", fmt::estimate(n)),
                    (ObjectKind::Table, Some(_)) => String::new(),
                    (ObjectKind::Table, None) => String::new(),
                    (kind, _) => kind.label().to_string(),
                };
                let label = format!("{}.{}", obj.schema, obj.name);
                let icon = if obj.kind == ObjectKind::Table { "table" } else { "view" };
                let row_label = label.clone();
                CommandItem::new()
                    .label(label)
                    .keywords([obj.name.clone()])
                    .child(move |_, cx| {
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(Icon::empty().path(icon_path(icon)).text_color(cx.theme().muted_foreground))
                            .child(div().flex_1().child(row_label.clone()))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(meta.clone()))
                    })
            });
            command = command.group(CommandGroup::new().label("Tables").items(items));
        }
        let command_items = commands().into_iter().map(|(label, icon, _, action)| {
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
                            .children(Kbd::binding_for_action(action.as_ref(), None, window)),
                    )
            })
        });
        command = command.group(CommandGroup::new().label("Commands").items(command_items));

        let commands_section = if has_tables { 1 } else { 0 };
        // Enter opens the table's preview without running it; ⌘↵ opens and runs.
        let confirm = {
            let workspace = workspace.clone();
            let tables = tables.clone();
            move |path: IndexPath, run: bool, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                if has_tables && path.section == 0 {
                    if let Some(obj) = tables.get(path.row) {
                        open_table(&workspace, obj, run, window, cx);
                    }
                } else if path.section == commands_section
                    && let Some((_, _, cmd, _)) = commands().into_iter().nth(path.row)
                {
                    _ = workspace.update(cx, |ws, cx| ws.run_command(cmd, window, cx));
                }
            }
        };
        let confirm = std::rc::Rc::new(confirm);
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
