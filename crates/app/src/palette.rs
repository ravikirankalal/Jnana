//! The ⌘K palette: tables of the active connection, then shell commands.

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, WindowExt as _,
    command::{Command, CommandGroup, CommandItem, CommandState},
    h_flex, kbd::Kbd,
};
use gpui_kit::{
    Action, App, AppContext as _, ParentElement as _, Styled as _, WeakEntity, Window, div, rems,
};
use jnana_connections::Connections;
use jnana_db::{DbObject, ObjectKind, fmt};
use jnana_ui::actions::{
    NewConnection, NewTab, OpenPreferences, RunScript, RunStatement, ToggleActivity, ToggleSidebar,
};
use jnana_ui::icon_path;

use crate::workspace::{ShellCommand, Workspace};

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
    let state = cx.new(|cx| CommandState::new(window, cx));
    let connections = Connections::global(cx).read(cx);
    let active = connections.active();
    let tables: Vec<DbObject> = active
        .and_then(|id| connections.schema(id))
        .map(|s| s.objects.clone())
        .unwrap_or_default();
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
                    (ObjectKind::Table, Some(n)) => format!("{} rows", fmt::estimate(n)),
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
                    .children(Kbd::binding_for_action(action.as_ref(), None, window))
            })
        });
        command = command.group(CommandGroup::new().label("Commands").items(command_items));

        let workspace = workspace.clone();
        let tables = tables.clone();
        let commands_section = if has_tables { 1 } else { 0 };
        command = command
            .on_confirm(move |path, window, cx| {
                window.close_dialog(cx);
                if has_tables && path.section == 0 {
                    let Some(obj) = tables.get(path.row).cloned() else { return };
                    let conns = Connections::global(cx).read(cx);
                    let Some(engine) = conns.active().and_then(|id| conns.profile(id)).map(|p| p.engine) else {
                        return;
                    };
                    let limit = jnana_ui::AppPrefs::global(cx).row_limit().min(1000);
                    let sql = jnana_db::preview_sql(engine, &obj, limit);
                    _ = workspace.update(cx, |ws, cx| ws.open_query(sql, true, window, cx));
                } else if path.section == commands_section
                    && let Some((_, _, cmd, _)) = commands().into_iter().nth(path.row)
                {
                    _ = workspace.update(cx, |ws, cx| ws.run_command(cmd, window, cx));
                }
            })
            .empty(|_, _, cx| {
                div()
                    .py_6()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("No tables or commands match.")
            })
            .footer(|_, _, cx| {
                h_flex()
                    .gap_4()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("↑↓ to move")
                    .child("↵ to open")
                    .child("Esc to close")
            });
        dialog.w(width).p_0().close_button(false).child(command)
    });
}
