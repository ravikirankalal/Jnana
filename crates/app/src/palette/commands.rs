//! The palette's actions: every shell command and pane command, each with a
//! stable id (what the palette remembers picks by), its icon, how it runs
//! and the action whose shortcut the row shows.

use gpui_kit::component::input::Search;
use gpui_kit::{Action, SharedString};
use jnana_ui::actions::{
    ChooseDetailsTable, CloseTab, CopyResults, DockOutput, ExplainAnalyze, ExplainStatement, FindInResults, FollowForeignKey, FormatSql, MaximizeOutput,
    NavigateBack, NavigateForward, NewConnection, NewTab, NextConnectionTab, NextQueryTab, OpenAsQuery, OpenPreferences,
    OpenScriptFile, OpenStatements, PrevConnectionTab, PrevQueryTab, RefreshSidebar, RenameTab, RunScript,
    RunStatement, RunTableQuery, SaveAll, SaveScript, SaveScriptAs, ShowAgentActivity, ShowConnectionsView, ShowDatabaseView, ShowHistory,
    ShowScriptsView, ShowWholeValue,
    ToggleActivity, ToggleDetails, ToggleEditMode, ToggleOutput, ToggleRawResults, ToggleSidebar,
};
use jnana_db::ThemeMode;
use jnana_ui::{AppIcon, OutputDock};

use crate::workspace::ShellCommand;

/// How a palette command runs.
pub enum Route {
    /// A workspace command.
    Shell(ShellCommand),
    /// Dispatch the action from the focused element (focus is back where the
    /// palette was opened); for actions the workspace root handles.
    Dispatch,
    /// Dispatch the action to the active query tab.
    Tab,
    /// Set the appearance preference to this theme.
    Theme(ThemeMode),
    /// The terminal in front: its settings sheet (`TerminalTab::open_settings`).
    TerminalSettings,
    /// The terminal in front: the reset dialog (`TerminalTab::reset_settings`).
    ResetTerminalSettings,
    /// Preferences, on its Terminal page.
    TerminalPreferences,
    /// The palette's Recent queries scope (`!`): the palette stays open.
    RecentQueries,
    /// Scan again for databases on this computer; the palette stays open,
    /// in its Connections scope (`+`), to show them arrive.
    ScanForDatabases,
    /// The Import from DBeaver dialog (`dialogs::import_dbeaver`).
    ImportDbeaver,
}

/// The terminal in front when the palette opened: its title and its
/// connection's name.
#[derive(Clone, Debug, PartialEq)]
pub struct FrontTerminal {
    pub name: String,
    pub connection: String,
}

/// One palette command: id, label, icon, how it runs, and the action whose
/// shortcut is shown (and that `Route::Dispatch` / `Route::Tab` send), with
/// the key context its binding lives in; `None` for a command with no binding.
pub struct PaletteCommand {
    pub id: &'static str,
    pub label: SharedString,
    pub icon: AppIcon,
    pub route: Route,
    pub action: Option<Box<dyn Action>>,
    pub context: Option<&'static str>,
    /// A pane command (the Panes group).
    pub pane: bool,
    /// The muted column at the right ("Terminal 1 on shop").
    pub meta: SharedString,
    /// Words that find it besides its label, after a first word that
    /// matches the label ("terminal set" finds "Preferences › Terminal").
    pub keywords: &'static str,
}

fn command(
    id: &'static str,
    label: impl Into<SharedString>,
    icon: AppIcon,
    route: Route,
    action: Option<Box<dyn Action>>,
) -> PaletteCommand {
    PaletteCommand {
        id,
        label: label.into(),
        icon,
        route,
        action,
        context: None,
        pane: false,
        meta: SharedString::default(),
        keywords: "",
    }
}

fn pane(id: &'static str, label: impl Into<SharedString>, icon: AppIcon, route: Route, action: Box<dyn Action>) -> PaletteCommand {
    PaletteCommand { pane: true, ..command(id, label, icon, route, Some(action)) }
}

/// Every command, then every pane command. `connection` names the connection
/// in front, whose tabs Save all saves; `dock` is where the output panel is,
/// so the dock command names the other side; `dark` is the theme showing,
/// so the theme command names the other one; `terminal` is the terminal in
/// front, which the terminal settings commands act on.
/// `dbeaver_wanted`: the last scan found DBeaver but could not read it, or
/// some of its scripts are missing, so Import from DBeaver… is offered (phase
/// 11d: the dialog is only the fallback when the scan's own import could not
/// happen).
/// `agent_activity`: an agent is connected to the connection in front, so Show agent
/// activity is offered (never a command that would do nothing).
/// `table_tab`: the tab in front is a table tab, so Open as query is offered.
pub fn all(
    connection: Option<&str>,
    dock: OutputDock,
    dark: bool,
    terminal: Option<&FrontTerminal>,
    dbeaver_wanted: bool,
    agent_activity: bool,
    table_tab: bool,
) -> Vec<PaletteCommand> {
    let mut out = commands(connection, dark);
    out.extend(table_tab_commands(table_tab));
    out.extend(import_commands(dbeaver_wanted));
    out.extend(terminal_commands(terminal));
    out.extend(pane_commands(dock, agent_activity));
    out
}

/// The table tab's commands (phase 22), only while a table tab is in front,
/// so neither is ever a command that does nothing:
/// - Run table: re-runs the table's read-only query (the tab's Run, ⌘↵ and
///   ⌘0). Its id is kept from "Run table query", so remembered picks still
///   match.
/// - Open as query: a new query tab on the same connection with the table
///   query in its editor, not run. It sends the workspace's own
///   `OpenAsQuery` (the path row's and the tab menu's), which has no key.
pub fn table_tab_commands(table_tab: bool) -> Vec<PaletteCommand> {
    if !table_tab {
        return Vec::new();
    }
    vec![
        PaletteCommand {
            keywords: "query refresh reload rerun",
            ..command("run-table-query", "Run table", AppIcon::Run, Route::Tab, Some(Box::new(RunTableQuery)))
        },
        PaletteCommand {
            keywords: "editor sql duplicate table",
            ..command("open-as-query", "Open as query", AppIcon::Query, Route::Dispatch, Some(Box::new(OpenAsQuery)))
        },
        PaletteCommand {
            keywords: "go to referenced row related",
            ..command("follow-key", "Follow foreign key", AppIcon::Follow, Route::Tab, Some(Box::new(FollowForeignKey)))
        },
    ]
}

/// "Schema of orders" (phase 34), only while a table tab is in front.
pub fn schema_of_table(table: &str) -> PaletteCommand {
    PaletteCommand {
        keywords: "open show schema map relations foreign keys columns",
        ..command("schema-of-table", format!("Schema of {table}"), AppIcon::SchemaMap, Route::Shell(ShellCommand::ShowSchema), None)
    }
}

/// "Edit schema of orders" (phase 35): the table of the tab in front.
pub fn edit_schema_of_table(table: &str) -> PaletteCommand {
    PaletteCommand {
        keywords: "alter table columns keys indexes change",
        ..command("edit-schema", format!("Edit schema of {table}"), AppIcon::Write, Route::Shell(ShellCommand::EditSchema), None)
    }
}

/// "New table in public" (phase 35), while a connection is in front.
pub fn new_table_in(schema: &str) -> PaletteCommand {
    PaletteCommand {
        keywords: "create table",
        ..command("new-table", format!("New table in {schema}"), AppIcon::Add, Route::Shell(ShellCommand::NewTable), None)
    }
}

/// Import from DBeaver…, only while the last scan could not read DBeaver or
/// some of its scripts are missing.
pub fn import_commands(dbeaver_wanted: bool) -> Vec<PaletteCommand> {
    if !dbeaver_wanted {
        return Vec::new();
    }
    vec![PaletteCommand {
        keywords: "dbeaver connections scripts",
        ..command("import-dbeaver", "Import from DBeaver…", AppIcon::Database, Route::ImportDbeaver, None)
    }]
}

/// The terminal settings commands (phase 6 decision 14, canvas 6.8), which
/// "terminal set" finds with New terminal: Terminal settings and Reset
/// terminal settings to defaults when a terminal is in front, and
/// Preferences › Terminal. (New terminal is with the other commands.)
pub fn terminal_commands(terminal: Option<&FrontTerminal>) -> Vec<PaletteCommand> {
    let mut out = Vec::new();
    if let Some(t) = terminal {
        out.push(PaletteCommand {
            meta: format!("{} on {}", t.name, t.connection).into(),
            ..command("terminal-settings", "Terminal settings", AppIcon::Settings, Route::TerminalSettings, None)
        });
        out.push(PaletteCommand {
            meta: t.name.clone().into(),
            keywords: "defaults",
            ..command(
                "reset-terminal-settings",
                "Reset terminal settings to defaults…",
                AppIcon::Reset,
                Route::ResetTerminalSettings,
                None,
            )
        });
    }
    out.push(PaletteCommand {
        meta: "defaults for new terminals".into(),
        keywords: "settings defaults",
        ..command("terminal-preferences", "Preferences › Terminal", AppIcon::Preferences, Route::TerminalPreferences, None)
    });
    out
}

/// "Reopen Shop": the connection just closed, while Reopen is offered.
pub fn reopen_connection(name: &str) -> PaletteCommand {
    command("reopen-connection", format!("Reopen {name}"), AppIcon::Reconnect, Route::Shell(ShellCommand::ReopenConnection), None)
}

/// The commands (the Actions group).
pub fn commands(connection: Option<&str>, dark: bool) -> Vec<PaletteCommand> {
    use ShellCommand as C;
    let save_all: SharedString = match connection {
        Some(name) => format!("Save all in {name}").into(),
        None => "Save all".into(),
    };
    // Names the theme it switches to, so ">theme" finds the one that applies.
    let (theme_label, theme_icon, theme) = if dark {
        ("Switch to light theme", AppIcon::Sun, ThemeMode::Light)
    } else {
        ("Switch to dark theme", AppIcon::Moon, ThemeMode::Dark)
    };
    #[allow(unused_mut)]
    let mut out = vec![
        command("run-statement", "Run statement", AppIcon::Run, Route::Shell(C::RunStatement), Some(Box::new(RunStatement))),
        command("run-file", "Run file", AppIcon::RunScript, Route::Shell(C::RunScript), Some(Box::new(RunScript))),
        // Opens the Statements dialog: pick one and Enter runs it.
        command("run-statement-pick", "Run statement…", AppIcon::Run, Route::Tab, Some(Box::new(OpenStatements))),
        // Both produce a plan; the label says which one also runs the statement.
        command("explain", "Explain", AppIcon::Explain, Route::Tab, Some(Box::new(ExplainStatement))),
        command("explain-analyze", "Explain analyze…", AppIcon::Explain, Route::Tab, Some(Box::new(ExplainAnalyze))),
        command("format-sql", "Format SQL", AppIcon::Format, Route::Shell(C::FormatSql), Some(Box::new(FormatSql))),
        // The shown result: copy in the format last chosen, or view it as text.
        command("copy-results", "Copy results", AppIcon::Copy, Route::Tab, Some(Box::new(CopyResults))),
        command("raw-results", "Show raw results", AppIcon::RawText, Route::Tab, Some(Box::new(ToggleRawResults))),
        command("find-results", "Find in results", AppIcon::Find, Route::Tab, Some(Box::new(FindInResults))),
        command("whole-value", "Show whole value", AppIcon::Maximize, Route::Tab, Some(Box::new(ShowWholeValue))),
        command("edit-rows", "Edit rows", AppIcon::Query, Route::Tab, Some(Box::new(ToggleEditMode))),
        // "Wrap lines" is what its button says.
        PaletteCommand { keywords: "wrap lines", ..command("word-wrap", "Toggle word wrap", AppIcon::WordWrap, Route::Shell(C::ToggleWordWrap), None) },
        PaletteCommand {
            context: Some("Input"),
            ..command("find-sql", "Find in SQL", AppIcon::Find, Route::Shell(C::Find), Some(Box::new(Search)))
        },
        command("new-tab", "New query tab", AppIcon::Add, Route::Shell(C::NewTab), Some(Box::new(NewTab))),
        command("open-script", "Open script…", AppIcon::Query, Route::Shell(C::OpenScriptFile), Some(Box::new(OpenScriptFile))),
        command("add-folder", "Add folder…", AppIcon::Schema, Route::Shell(C::AddFolder), None),
        command("save-script", "Save script", AppIcon::Query, Route::Shell(C::SaveScript), Some(Box::new(SaveScript))),
        command("save-script-as", "Save script as…", AppIcon::Query, Route::Shell(C::SaveScriptAs), Some(Box::new(SaveScriptAs))),
        command("save-all", save_all, AppIcon::Query, Route::Shell(C::SaveAll), Some(Box::new(SaveAll))),
        command("rename-tab", "Rename tab…", AppIcon::Query, Route::Shell(C::RenameTab), Some(Box::new(RenameTab))),
        command("duplicate-tab", "Duplicate tab", AppIcon::Query, Route::Shell(C::DuplicateTab), None),
        command("close-tab", "Close tab",AppIcon::Close, Route::Shell(C::CloseTab), Some(Box::new(CloseTab))),
        // Ids kept from the connection strip, so remembered picks still match.
        command("prev-connection-tab", "Previous connection", AppIcon::Back, Route::Shell(C::PrevConnectionTab), Some(Box::new(PrevConnectionTab))),
        command("next-connection-tab", "Next connection", AppIcon::Forward, Route::Shell(C::NextConnectionTab), Some(Box::new(NextConnectionTab))),
        command("prev-query-tab", "Previous tab", AppIcon::Back, Route::Shell(C::PrevQueryTab), Some(Box::new(PrevQueryTab))),
        command("next-query-tab", "Next tab", AppIcon::Forward, Route::Shell(C::NextQueryTab), Some(Box::new(NextQueryTab))),
        command("move-tab-left", "Move tab left", AppIcon::Back, Route::Shell(C::MoveTabLeft), Some(Box::new(jnana_ui::actions::MoveTabLeft))),
        command("move-tab-right", "Move tab right", AppIcon::Forward, Route::Shell(C::MoveTabRight), Some(Box::new(jnana_ui::actions::MoveTabRight))),
        command("reopen-closed-tab", "Reopen closed tab", AppIcon::Query, Route::Shell(C::ReopenClosedTab), Some(Box::new(jnana_ui::actions::ReopenClosedTab))),
        // A table tab's trail first, then the tabs visited.
        PaletteCommand {
            keywords: "previous table tab",
            ..command("back", "Back", AppIcon::Back, Route::Shell(C::NavigateBack), Some(Box::new(NavigateBack)))
        },
        PaletteCommand {
            keywords: "next table tab",
            ..command("forward", "Forward", AppIcon::Forward, Route::Shell(C::NavigateForward), Some(Box::new(NavigateForward)))
        },
        // The terminal (phase 6): one on the connection in front; Clear and
        // history search act on the terminal that has focus.
        // "terminal set" finds it with the terminal settings commands.
        PaletteCommand {
            meta: connection.map(|c| format!("on {c}")).unwrap_or_default().into(),
            keywords: "settings",
            ..command("new-terminal", "New terminal", AppIcon::Terminal, Route::Shell(C::NewTerminal), Some(Box::new(jnana_terminal::OpenTerminal)))
        },
        PaletteCommand {
            context: Some(jnana_terminal::CONTEXT),
            ..command("clear-terminal", "Clear terminal", AppIcon::Terminal, Route::Dispatch, Some(Box::new(jnana_terminal::ClearBlocks)))
        },
        PaletteCommand {
            context: Some(jnana_terminal::CONTEXT),
            ..command("search-terminal-history", "Search terminal history", AppIcon::History, Route::Dispatch, Some(Box::new(jnana_terminal::SearchHistory)))
        },
        // ↵ on it shows the first page; ⌘N keeps opening the palette at
        // Connections (whose last row is this one).
        command("new-connection", "New connection…", AppIcon::Add, Route::Shell(C::ShowStartPage), Some(Box::new(NewConnection))),
        PaletteCommand {
            keywords: "find discover import found scan",
            ..command("scan-for-databases", "Look for databases", AppIcon::Refresh, Route::ScanForDatabases, None)
        },
        command("close-connection", "Close connection", AppIcon::Close, Route::Shell(C::CloseConnection), None),
        // Phase 21: the header's switcher, and the "+" menu's Table or view….
        command("switch-connection", "Switch connection…", AppIcon::Connections, Route::Shell(C::OpenSwitcher), None),
        command("new-table-tab", "Open table or view…", AppIcon::Table, Route::Shell(C::NewTableTab), Some(Box::new(jnana_ui::actions::NewTableTab))),
        // Queries (decision 8, renamed in phase 12): the palette's own `!`
        // scope, shown with ⌘Y, the key that opens it from anywhere.
        PaletteCommand {
            keywords: "recent history names",
            ..command("recent-queries", "Queries", AppIcon::History, Route::RecentQueries, Some(Box::new(ShowHistory)))
        },
        // Phase 12: on the query tab in front (no keys; the tab handles them).
        PaletteCommand {
            context: Some(jnana_ui::actions::QUERY_CONTEXT),
            keywords: "name",
            ..command("rename-query", "Rename query…", AppIcon::Write, Route::Tab, Some(Box::new(jnana_ui::actions::RenameQuery)))
        },
        PaletteCommand {
            context: Some(jnana_ui::actions::QUERY_CONTEXT),
            keywords: "names comment",
            ..command(
                "name-queries-in-file",
                "Name queries in this file",
                AppIcon::Write,
                Route::Tab,
                Some(Box::new(jnana_ui::actions::NameQueriesInFile)),
            )
        },
        command("preferences", "Preferences…", AppIcon::Preferences, Route::Shell(C::Preferences), Some(Box::new(OpenPreferences))),
        command("switch-theme", theme_label, theme_icon, Route::Theme(theme), None),
        PaletteCommand {
            keywords: "upgrade new version release",
            ..command("check-updates", "Check for updates", AppIcon::Refresh, Route::Shell(C::CheckForUpdates), None)
        },
        PaletteCommand {
            keywords: "bug crash feedback send",
            ..command("report-problem", "Report a problem…", AppIcon::Bug, Route::Shell(C::ReportProblem), None)
        },
    ];
    // The Mocks window, a dev tool: only in a debug build with the `mocks`
    // feature, so the palette never offers a command that cannot run.
    #[cfg(all(feature = "mocks", debug_assertions))]
    out.push(PaletteCommand {
        keywords: "boards mockups design prototype",
        ..command("show-mocks", "Show mocks", AppIcon::Watch, Route::Shell(C::ShowMocks), None)
    });
    out
}

/// The pane commands (the Panes group), each with its shortcut. The dock
/// command names the side it moves the output panel to. Show agent activity
/// (the Agent page; no key, ⌘J is a query tab's Activity) is there only
/// while `agent_activity`: an agent is connected to the connection in front.
pub fn pane_commands(dock: OutputDock, agent_activity: bool) -> Vec<PaletteCommand> {
    use ShellCommand as C;
    let dock_label = match dock {
        OutputDock::Bottom => "Dock results panel right",
        OutputDock::Right => "Dock results panel at the bottom",
    };
    let agent = agent_activity.then(|| {
        pane("agent-activity", "Show agent activity", AppIcon::Agent, Route::Shell(C::ShowAgentActivity), Box::new(ShowAgentActivity))
    });
    let mut out = vec![
        pane("toggle-output", "Toggle results panel", AppIcon::OutputPanel, Route::Shell(C::ToggleOutput), Box::new(ToggleOutput)),
        pane("maximize-output", "Maximize results panel", AppIcon::Maximize, Route::Shell(C::MaximizeOutput), Box::new(MaximizeOutput)),
        pane("dock-output", dock_label, AppIcon::DockRight, Route::Shell(C::DockOutput), Box::new(DockOutput)),
        pane("toggle-details", "Toggle table details", AppIcon::Inspector, Route::Shell(C::ToggleDetails), Box::new(ToggleDetails)),
        pane("choose-details", "Choose a table for the details…", AppIcon::Inspector, Route::Shell(C::ChooseDetailsTable), Box::new(ChooseDetailsTable)),
        pane("toggle-sidebar", "Toggle sidebar", AppIcon::Sidebar, Route::Shell(C::ToggleSidebar), Box::new(ToggleSidebar)),
        // The workspace root handles it (⌘⇧O, phase 11f).
        pane("connections-view", "Show Connections page", AppIcon::Connections, Route::Dispatch, Box::new(ShowConnectionsView)),
        pane("database-view", "Show Database view", AppIcon::Database, Route::Shell(C::ShowDatabaseView), Box::new(ShowDatabaseView)),
        pane("scripts-view", "Show Scripts view", AppIcon::Scripts, Route::Shell(C::ShowScriptsView), Box::new(ShowScriptsView)),
    ];
    out.extend(agent);
    out.push(pane("refresh-sidebar", "Refresh sidebar", AppIcon::Refresh, Route::Shell(C::RefreshSidebar), Box::new(RefreshSidebar)));
    out.push(pane("toggle-activity", "Show activity", AppIcon::Activity, Route::Shell(C::ToggleActivity), Box::new(ToggleActivity)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_every_pane_command_has_a_shortcut_and_a_route() {
        let terminal = FrontTerminal { name: "Terminal 1".into(), connection: "nfs-prod".into() };
        // Every command, with every terminal settings target in the tree.
        let mut all: Vec<PaletteCommand> = commands(Some("nfs-prod"), true);
        all.extend(table_tab_commands(true));
        all.extend(import_commands(true));
        all.extend(terminal_commands(Some(&terminal)));
        all.extend(pane_commands(OutputDock::Bottom, true));
        let mut ids: Vec<&str> = all.iter().map(|c| c.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "ids are unique");
        assert!(ids.contains(&"connections-view"), "Show Connections page (⌘⇧O)");
        for entry in pane_commands(OutputDock::Bottom, true) {
            assert!(entry.pane);
            assert!(entry.action.is_some(), "{} has no shortcut", entry.label);
            // Show Connections page goes to the workspace root as its action.
            assert!(matches!(entry.route, Route::Shell(_)) || entry.id == "connections-view", "{}", entry.label);
        }
    }

    #[test]
    fn labels_name_the_connection_and_the_dock_side() {
        let labels: Vec<String> = commands(Some("nfs-prod"), true).iter().map(|c| c.label.to_string()).collect();
        assert!(labels.iter().any(|l| l == "Save all in nfs-prod"), "Save all names the connection it saves");
        assert!(labels.iter().any(|l| l == "New connection…"));
        assert!(labels.iter().any(|l| l == "Switch to light theme"), "in the dark theme");
        let light: Vec<String> = commands(None, false).iter().map(|c| c.label.to_string()).collect();
        assert!(light.iter().any(|l| l == "Switch to dark theme") && !light.iter().any(|l| l == "Switch to light theme"));
        assert_eq!(pane_commands(OutputDock::Bottom, false)[2].label, "Dock results panel right");
        assert_eq!(pane_commands(OutputDock::Right, false)[2].label, "Dock results panel at the bottom");
    }

    #[test]
    fn show_agent_activity_only_while_an_agent_is_connected() {
        let ids = |available| pane_commands(OutputDock::Bottom, available).iter().map(|c| c.id).collect::<Vec<_>>();
        assert!(!ids(false).contains(&"agent-activity"), "never a command that does nothing");
        let on = ids(true);
        let at = on.iter().position(|id| *id == "agent-activity").expect("offered while an agent is connected");
        assert_eq!(on[at - 1], "scripts-view", "next to the Scripts view");
        let entry = pane_commands(OutputDock::Bottom, true).into_iter().find(|c| c.id == "agent-activity").unwrap();
        assert_eq!(entry.label, "Show agent activity");
        assert!(matches!(entry.route, Route::Shell(ShellCommand::ShowAgentActivity)));
    }

    #[test]
    fn import_from_dbeaver_only_when_the_scan_could_not_read_it() {
        assert!(import_commands(false).is_empty());
        let cmds = import_commands(true);
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].label, "Import from DBeaver…");
        assert!(matches!(cmds[0].route, Route::ImportDbeaver));
        let labels = |unread| all(None, OutputDock::Bottom, false, None, unread, false, false).iter().map(|c| c.label.to_string()).collect::<Vec<_>>();
        assert!(labels(true).contains(&"Import from DBeaver…".to_string()));
        assert!(!labels(false).contains(&"Import from DBeaver…".to_string()));
    }

    #[test]
    fn open_as_query_only_with_a_table_tab_in_front() {
        assert!(table_tab_commands(false).is_empty(), "never a command that does nothing");
        let cmds = table_tab_commands(true);
        assert_eq!(cmds.len(), 3);
        assert_eq!((cmds[2].id, cmds[2].label.as_ref()), ("follow-key", "Follow foreign key"));
        let run = &cmds[0];
        assert_eq!((run.id, run.label.as_ref()), ("run-table-query", "Run table"), "the tab's Run, by its Phase 22 name");
        assert!(matches!(run.route, Route::Tab));
        assert!(run.action.as_ref().is_some_and(|a| a.partial_eq(&RunTableQuery)));
        assert!(!commands(None, false).iter().any(|c| c.id == "run-table-query"), "not offered without a table tab");
        let entry = &cmds[1];
        assert_eq!((entry.id, entry.label.as_ref()), ("open-as-query", "Open as query"));
        assert!(matches!(entry.route, Route::Dispatch), "the workspace's own action, not a second one");
        let action = entry.action.as_ref().expect("sends OpenAsQuery");
        assert!(action.partial_eq(&OpenAsQuery));
        assert!(entry.context.is_none() && !entry.pane);
        let ids = |table_tab| all(None, OutputDock::Bottom, false, None, false, false, table_tab).iter().map(|c| c.id).collect::<Vec<_>>();
        assert!(ids(true).contains(&"open-as-query"));
        assert!(!ids(false).contains(&"open-as-query"));
    }

    #[test]
    fn terminal_settings_commands_need_a_terminal_in_front() {
        let terminal = FrontTerminal { name: "Terminal 1".into(), connection: "shop".into() };
        let labels = |cmds: Vec<PaletteCommand>| cmds.iter().map(|c| c.label.to_string()).collect::<Vec<_>>();
        assert_eq!(
            labels(terminal_commands(Some(&terminal))),
            vec!["Terminal settings", "Reset terminal settings to defaults…", "Preferences › Terminal"],
            "as drawn on board 6.8"
        );
        assert_eq!(labels(terminal_commands(None)), vec!["Preferences › Terminal"], "no terminal in front");
        let cmds = terminal_commands(Some(&terminal));
        assert_eq!(cmds[0].meta, "Terminal 1 on shop");
        assert_eq!(cmds[1].meta, "Terminal 1");
        assert_eq!(cmds[2].meta, "defaults for new terminals");
        let new_terminal = commands(Some("shop"), true).into_iter().find(|c| c.id == "new-terminal").unwrap();
        assert_eq!(new_terminal.meta, "on shop");
        assert!(new_terminal.keywords.contains("settings"), "“terminal set” finds it too");
    }
}
